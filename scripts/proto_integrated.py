"""One forward index built with the numbered-street address profile.

Run via proto_world_trial.py. All steps share a disposable runner filesystem.
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import urllib.parse
import urllib.request
from pathlib import Path

from scripts import proto_address_trial as addresses
from scripts.proto_world_trial import BIN, HERE, LIMITS, combine, count, local_server, stage, submitted_checks


def source_queries(work):
    from scripts.proto_forward_checks import match_targets

    # Sample current inputs before export. Use local names, no geographic
    # hint, at most 50 per country. Log aggregates only.
    db = addresses.database(work)
    db.execute("LOAD spatial")
    src = work / "source/*.parquet"
    samples = db.execute("""
        WITH sample AS (
            SELECT id, country, trim(street) AS road, trim(number) AS house,
                   coalesce(nullif(trim(address_levels[-1].value), ''), trim(postal_city)) AS town,
                   st_x(geometry) AS lon, st_y(geometry) AS lat,
                   coalesce(trim(unit), '') <> '' AS has_unit
            FROM read_parquet(?)
            WHERE hash(id) % 20000 = 0 AND trim(street) <> '' AND trim(number) <> ''
        )
        SELECT * FROM sample WHERE town <> '' AND country <> ''
        QUALIFY row_number() OVER (PARTITION BY country ORDER BY hash(id), id) <= 50
        ORDER BY country, id
    """, [str(src)]).fetchall()
    source, eligible = db.execute("""
        SELECT count(*), count(*) FILTER (WHERE trim(street) <> '' AND trim(number) <> '')
        FROM read_parquet(?)
    """, [str(src)]).fetchone()
    match_targets(db, src, work / "matched.json")
    db.close()
    if not samples or source != int((work / "source-count").read_text()):
        raise ValueError("no sample or incomplete address source")
    print(f"COVERAGE source={source} eligible={eligible} sampled={len(samples)}")
    (work / "sample.json").write_text(json.dumps(samples))
    return eligible


def pack(path):
    # Save space during the posting merge. Restore each chunk in order,
    # discarding it immediately so a second whole file never has to fit.
    pieces = path.parent / "pieces"
    pieces.mkdir()
    digest = hashlib.sha256()
    with path.open("rb") as src:
        i = 0
        while chunk := src.read(256 << 20):
            digest.update(chunk)
            subprocess.run(["zstd", "-q", "-3", "-o", pieces / f"{i:06}.zst"], input=chunk, check=True)
            i += 1
    if not i:
        raise ValueError("empty number blocks")
    (pieces / "sha256").write_text(digest.hexdigest())
    print(f"COVERAGE number_bytes={path.stat().st_size} compressed={sum(p.stat().st_size for p in pieces.glob('*.zst'))}")
    path.unlink()


def restore(path):
    pieces = path.parent / "pieces"
    with path.open("xb") as out:
        for chunk in sorted(pieces.glob("*.zst")):
            subprocess.run(["zstd", "-qdc", chunk], stdout=out, check=True)
            chunk.unlink()
    with path.open("rb") as src:
        if hashlib.file_digest(src, "sha256").hexdigest() != (pieces / "sha256").read_text():
            raise ValueError("number blocks changed during compression")
    shutil.rmtree(pieces)


def join(work, release):
    rows = work / "rows.tsv"
    streets = work / "streets.tsv"
    stamped = work / "address-streets.tsv"
    joined = work / "joined.tsv"
    stage("stamp-addresses", "env", f"PYTHON={sys.executable}", f"STAMP_ARGS={' '.join(LIMITS)}",
          "bash", HERE / "proto_stamp_all.sh", release, streets, stamped)
    n = count(streets)
    if count(stamped) != n:
        raise ValueError("address street count changed while stamping")
    streets.unlink()
    expected = count(rows) + n + count(work / "postcodes.tsv")
    stage("join", BIN / "proto-join", "--stamped", rows, stamped, work / "street-postcodes.tsv",
          work / "postcodes.tsv", joined)
    if count(joined) != expected:
        raise ValueError("lost rows joining the address data")
    joined.replace(rows)
    for path in [stamped, work / "postcodes.tsv", work / "street-postcodes.tsv"]:
        path.unlink()
    print(f"COVERAGE joined={expected} address_streets={n}")


def build(work):
    rows, index = work / "rows.tsv", work / "index"
    expected = count(rows)
    print(f"COVERAGE rows={expected} bytes={rows.stat().st_size}")
    codec = ["--snappy-records"] if os.getenv("SNAPPY_RECORDS") == "1" else []
    stage("index", BIN / "proto-build", "--drop-input", *codec, rows, index)
    if json.loads((index / "meta.json").read_text())["records"] != expected:
        raise ValueError("record count changed during indexing")
    restore(index / "numbers.bin")
    stage("names", BIN / "proto-names", index)
    if os.getenv("WITH_SUGGEST") == "1":
        stage("suggest", BIN / "proto-suggest", index)
    if os.getenv("WITH_REVERSE") == "1":
        stage("reverse", BIN / "proto-reverse", index)
        expected = int((work / "eligible").read_text())
        if (index / "reverse-points.bin").stat().st_size != expected * 12:
            raise ValueError("reverse point count differs from address source")
        print(f"CHECK reverse_points={expected}")
    print(f"COVERAGE index_bytes={sum(p.stat().st_size for p in index.iterdir() if p.is_file())}")


def sample_checks(url, work):
    from collections import Counter, defaultdict

    def score(text, key, lat, lon, number):
        query = urllib.parse.urlencode(dict(q=text, autocomplete="false", limit=10))
        with urllib.request.urlopen(url + "/v2/search?" + query, timeout=60) as response:
            features = json.load(response)["features"]
        exact = near = 0
        number_near_first = 0
        for i, f in enumerate(features, 1):
            props = f["properties"]["geocoding"]
            if props["layer"] != "address":
                continue
            x, y = f["geometry"]["coordinates"]
            if not exact and f.get("id") == key:
                exact = i
            if not near and addresses.metres(lat, lon, y, x) <= 50:
                near = i
                number_near_first = int(i == 1 and props.get("housenumber", "").casefold() == number.casefold())
        return dict(n=1, number_near_first=number_near_first, id_first=int(exact == 1), id_ten=int(bool(exact)),
                    near_first=int(near == 1), near_ten=int(bool(near)))

    groups = defaultdict(Counter)
    diagnostic = defaultdict(Counter)
    for key, country, street, number, town, lon, lat, unit in json.loads((work / "sample.json").read_text()):
        scores = score(f"{street} {number}, {town}, {country}", key, lat, lon, number)
        for label in (country, "all", "unit" if unit else "no_unit"):
            groups[label].update(scores)
        # This diagnostic knows the field boundaries. Never use it to
        # score normal queries or to choose among returned candidates.
        if country in ("CO", "SK", "TW"):
            compact = "".join(ch for ch in number if ch.isalnum())
            diagnostic[country].update(score(f"{compact} {street}, {town}, {country}", key, lat, lon, number))
    for label, counts in sorted(groups.items()):
        print("SAMPLE", label, json.dumps(dict(counts)))
    for country, counts in sorted(diagnostic.items()):
        print("COMPACT_FIRST", country, json.dumps(dict(counts)))


def check_reverse(url, work):
    # At source coordinates a colocated unit may win the tie.
    sample = json.loads((work / "sample.json").read_text())
    if not sample:
        raise ValueError("no reverse probes")
    for _, _, _, _, _, lon, lat, _ in sample:
        params = urllib.parse.urlencode(dict(lon=lon, lat=lat, layer="address", limit=1, radius=0.05, debug=1))
        with urllib.request.urlopen(url + "/v2/reverse?" + params, timeout=30) as response:
            body = json.load(response)
        if not body["debug"]["certain"] or not body["features"]:
            raise ValueError("no certain nearest address at source point")
        answer = body["features"][0]
        x, y = answer["geometry"]["coordinates"]
        if answer["properties"]["geocoding"]["layer"] != "address" or addresses.metres(lat, lon, y, x) > 0.02:
            raise ValueError("wrong reverse address location")
    print(f"CHECK reverse_source_locations={len(sample)}")


def check(work):
    with local_server(work / "index") as url:
        sample_checks(url, work)
        if os.getenv("WITH_REVERSE") == "1" or (work / "index/reverse-points.bin").is_file():
            check_reverse(url, work)
        stage("suites", sys.executable, "-m", "scripts.proto_forward_checks", url, work / "matched.json",
              "--report", work / "forward-report.json")
        submitted_checks(url, work)
        stage("queries", sys.executable, HERE / "proto_trial_checks.py", url)


def run(release, work, step):
    if step == "fetch":
        addresses.fetch(release, work)
    elif step == "numbers":
        eligible = source_queries(work)
        (work / "eligible").write_text(str(eligible))
        addresses.numbers(work, eligible)
        pack(work / "index/numbers.bin")
        print(f"COVERAGE expected_addresses={eligible}")
    elif step == "join":
        join(work, release)
    elif step == "index":
        build(work)
    elif step == "check":
        check(work)
    else:
        combine(release, step, work)


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]), sys.argv[3])
