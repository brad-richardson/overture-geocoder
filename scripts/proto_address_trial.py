"""Disposable world address and reverse trial on a single standard runner.

Run via proto_world_trial.py, with the steps in v2-world-trial.yml. The
reference answers come from source points, before projection or encoding.
"""
import hashlib
import json
import math
import shutil
import subprocess
import sys
import urllib.parse
import urllib.request
from collections import defaultdict
from pathlib import Path

from scripts.proto_world_trial import BIN, HERE, LIMITS, count, local_server, stage


def database(work):
    import duckdb

    db = duckdb.connect()
    db.execute("SET threads=4; SET memory_limit='6GB'; SET preserve_insertion_order=false")
    db.execute("SET temp_directory = ?", [str(work / "spill")])
    return db


def fetch(release, work):
    # Read every file without a bbox filter so even unnumbered and
    # streetless source rows are included in the coverage accounting.
    work.mkdir()
    src = work / "source"
    src.mkdir()
    db = database(work)
    db.execute("INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8")
    url = f"s3://overturemaps-us-west-2/release/{release}/theme=addresses/type=address/*.parquet"
    files = sorted(row[0] for row in db.execute("SELECT file FROM glob(?)", [url]).fetchall())
    if not files or len(files) != len(set(files)):
        raise ValueError("empty or duplicated address listing")
    total = 0
    for i, path in enumerate(files):
        total += db.execute("""
            COPY (SELECT id, country, address_levels, postal_city, postcode, street, number, unit, geometry
                  FROM read_parquet(?)) TO ? (FORMAT PARQUET, COMPRESSION ZSTD)
        """, [path, str(src / f"{i:05}.parquet")]).fetchone()[0]
    db.close()
    (work / "source-count").write_text(str(total))
    digest = hashlib.sha256("\n".join(files).encode()).hexdigest()
    print(f"COVERAGE files={len(files)} source={total} listing={digest}")


def metres(lat, lon, y, x):
    a = (math.sin(math.radians(lat - y) / 2) ** 2
         + math.cos(math.radians(lat)) * math.cos(math.radians(y))
         * math.sin(math.radians(lon - x) / 2) ** 2)
    return 12_742_000 * math.asin(math.sqrt(a))


def nearest(lat, lon, rows):
    distances = [(metres(lat, lon, y, x), key) for key, y, x in rows]
    best = min(d for d, _ in distances)
    # Several units can legitimately share a point.
    return dict(lat=lat, lon=lon, metres=best,
                ids=sorted(key for d, key in distances if d <= best + 1e-6))


def reference(work, sample_mod=150000):
    db = database(work)
    db.execute("LOAD spatial")
    db.execute(f"""
        CREATE VIEW source AS
        SELECT id, country, round(st_y(geometry), 7) AS y, round(st_x(geometry), 7) AS x,
               street IS NOT NULL AND trim(street) <> '' AND
               number IS NOT NULL AND trim(number) <> '' AS eligible
        FROM read_parquet('{work}/source/*.parquet')
    """)
    total, kept, countries = db.execute("""
        SELECT count(*), count(*) FILTER (WHERE eligible),
               count(DISTINCT country) FILTER (WHERE eligible) FROM source
    """).fetchone()
    if total != int((work / "source-count").read_text()) or not kept:
        raise ValueError("source count mismatch or no eligible addresses")
    # Exact and 8 m north probes. Each seed is at least .001 degrees
    # inside its .005 degree square. Below 80 degrees latitude, even the
    # nearest longitude boundary is over 19 m away. No closer point can
    # be outside that square. Read *all* eligible points in those squares.
    db.execute("""
        CREATE TABLE seeds AS
        SELECT country, y, x, floor(y*200) AS cy, floor(x*200) AS cx
        FROM source WHERE eligible AND hash(id) % ? = 0 AND abs(y) < 80
          AND y*200 - floor(y*200) BETWEEN 0.2 AND 0.8
          AND x*200 - floor(x*200) BETWEEN 0.2 AND 0.8
        ORDER BY id LIMIT 2000
    """, [sample_mod])
    seeds = db.execute("SELECT * FROM seeds").fetchall()
    if not seeds:
        raise ValueError("empty reference sample")
    points = defaultdict(list)
    for key, lat, lon, cy, cx in db.execute("""
        SELECT id, y, x, cy, cx FROM source
        JOIN (SELECT DISTINCT cy, cx FROM seeds)
          ON floor(y*200) = cy AND floor(x*200) = cx
        WHERE eligible
    """).fetchall():
        points[cy, cx].append((str(key), lat, lon))
    db.close()
    cases = [nearest(y + offset, x, points[cy, cx])
             for _, y, x, cy, cx in seeds for offset in (0, 0.000072)]
    (work / "reference.json").write_text(json.dumps(dict(kept=kept, cases=cases)))
    print(f"COVERAGE source={total} eligible={kept} no_street_or_number={total-kept} "
          f"countries={countries} queries={len(cases)} sample_countries={len({s[0] for s in seeds})}")


def numbers(work):
    # Keep one sorted run at a time, avoiding a second global, uncompressed copy.
    index = work / "index"
    index.mkdir()
    command = [sys.executable, HERE / "proto_export_addresses.py",
               "--source", work / "source/*.parquet", "--output", "-",
               "--temp", work / "sort", "--threads", "4", "--memory", "6GB",
               "--run-rows", "20000000"]
    with subprocess.Popen(command, stdout=subprocess.PIPE) as producer:
        try:
            subprocess.run([BIN / "proto-numbers", "/dev/stdin", work / "streets.tsv",
                            index / "numbers.bin", work / "postcodes.tsv", work / "street-postcodes.tsv"],
                           stdin=producer.stdout, check=True)
        finally:
            producer.stdout.close()
        if producer.wait():
            raise subprocess.CalledProcessError(producer.returncode, command)
    print(f"COVERAGE streets={count(work / 'streets.tsv')} postcodes={count(work / 'postcodes.tsv')}")
    shutil.rmtree(work / "source")


def stamp(release, work):
    root = work / "divisions"
    stage("divisions", sys.executable, HERE / "proto_fetch_area.py", "--release", release,
          "--out", root, "--bbox", "-180", "-90", "180", "90", *LIMITS,
          "--only", "theme=divisions/type=division", "--only", "theme=divisions/type=division_area")
    stage("stamp", "env", f"PYTHON={sys.executable}", f"STAMP_ARGS={' '.join(LIMITS)}",
          f"STAMP_LOCAL_ROOT={root}", "bash", HERE / "proto_stamp_all.sh", release,
          work / "streets.tsv", work / "rows.tsv")
    if count(work / "streets.tsv") != count(work / "rows.tsv"):
        raise ValueError("street count changed during stamping")
    shutil.rmtree(root)
    shutil.rmtree(work / "stamp-cache")


def build(work):
    index = work / "index"
    stage("street-index", BIN / "proto-build", "--drop-input", work / "rows.tsv", index)
    if json.loads((index / "meta.json").read_text())["records"] != count(work / "streets.tsv"):
        raise ValueError("street count changed during indexing")
    stage("reverse", BIN / "proto-reverse", index)


def matches(case, body):
    if not body["debug"]["certain"] or len(body["features"]) != 1:
        return False
    feature = body["features"][0]
    address = feature["properties"]["geocoding"]
    lon, lat = feature["geometry"]["coordinates"]
    return (address["layer"] == "address" and address.get("id") in case["ids"]
            and bool(address.get("street")) and bool(address.get("housenumber"))
            # Server uses 111,320 m per degree and rounds to cm. The spherical
            # reference differs by up to 9 mm at the farthest (8 m) probe.
            and abs(address["distance"] * 1000 - case["metres"]) <= 0.015
            and abs(metres(case["lat"], case["lon"], lat, lon) - case["metres"]) <= 0.01)


def check(work):
    index = work / "index"
    ref = json.loads((work / "reference.json").read_text())
    size = (index / "reverse-points.bin").stat().st_size
    if size != 12 * ref["kept"]:
        raise ValueError(f"expected {ref['kept']} address points, got {size} bytes")
    print(f"CHECK reverse_points={size//12} index_bytes={sum(p.stat().st_size for p in index.iterdir() if p.is_file())}")
    reads = []
    wrong = 0
    with local_server(index) as url:
        for case in ref["cases"]:
            params = urllib.parse.urlencode(dict(lat=case["lat"], lon=case["lon"], layer="address",
                                                 radius=0.05, limit=1, debug=1))
            with urllib.request.urlopen(url + "/v2/reverse?" + params, timeout=30) as response:
                body = json.load(response)
            reads.append(body["debug"]["reads"])
            if not matches(case, body):
                if wrong < 5:
                    print(f"mismatch at probe {len(reads)}: {body['debug']}")
                wrong += 1
    reads.sort()
    print(f"CHECK reverse_queries={len(reads)} wrong={wrong} reads_p50={reads[len(reads)//2]} "
          f"reads_p95={reads[math.ceil(0.95*len(reads))-1]}")
    if wrong:
        raise ValueError("reverse answers differ from source")


if __name__ == "__main__":
    release, folder, step = sys.argv[1:]
    work = Path(folder)
    if step == "fetch":
        fetch(release, work)
    elif step == "stamp":
        stamp(release, work)
    else:
        {"reference": reference, "numbers": numbers, "index": build, "check": check}[step](work)
