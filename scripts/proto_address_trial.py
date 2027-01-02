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
from collections import Counter, defaultdict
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
        if (i + 1) % 8 == 0:
            print(f"FETCH addresses files={i+1}/{len(files)} rows={total}", flush=True)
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


def reference(work, sample_mod=150000, all_points=False):
    db = database(work)
    db.execute("LOAD spatial")
    db.execute(f"""
        CREATE VIEW source AS
        SELECT id, country, round(st_y(geometry), 7) AS y, round(st_x(geometry), 7) AS x,
               coalesce(trim(street), '') <> '' AS has_street,
               coalesce(trim(number), '') <> '' AS has_number
        FROM read_parquet('{work}/source/*.parquet')
    """)
    for street, number, rows in db.execute("""
        SELECT has_street, has_number, count(*) FROM source GROUP BY ALL ORDER BY 1,2
    """).fetchall():
        print(f"COVERAGE street={street} number={number} rows={rows}")
    where = "TRUE" if all_points else "has_street AND has_number"
    db.execute(f"CREATE VIEW eligible AS SELECT * FROM source WHERE {where}")
    total = db.execute("SELECT count(*) FROM source").fetchone()[0]
    kept, countries = db.execute("SELECT count(*), count(DISTINCT country) FROM eligible").fetchone()
    if total != int((work / "source-count").read_text()) or not kept:
        raise ValueError("source count mismatch or no eligible addresses")
    # Exact and 8 m north probes. Each seed is at least .001 degrees
    # inside its .005 degree square. Below 80 degrees latitude, even the
    # nearest longitude boundary is over 19 m away. No closer point can
    # be outside that square. Read *all* eligible points in those squares.
    # Oversample rare missing-field combinations in the all-points
    # trial. These checks test coverage, not the distribution of traffic.
    db.execute("""
        CREATE TABLE seeds AS
        SELECT country, y, x, floor(y*200) AS cy, floor(x*200) AS cx
        FROM eligible WHERE hash(id) % (
            CASE WHEN has_street AND has_number THEN ?
                 WHEN has_street THEN ? WHEN has_number THEN ? ELSE ? END
        ) = 0 AND abs(y) < 80
          AND y*200 - floor(y*200) BETWEEN 0.2 AND 0.8
          AND x*200 - floor(x*200) BETWEEN 0.2 AND 0.8
        QUALIFY row_number() OVER (PARTITION BY has_street, has_number ORDER BY hash(id))
            <= CASE WHEN has_street AND has_number THEN 2000 ELSE 250 END
        ORDER BY id
    """, [sample_mod, max(1, sample_mod // 3), max(1, sample_mod // 15), max(1, sample_mod // 100)])
    seeds = db.execute("SELECT * FROM seeds").fetchall()
    if not seeds:
        raise ValueError("empty reference sample")
    points = defaultdict(list)
    shapes = {}
    for key, lat, lon, cy, cx, street, number in db.execute("""
        SELECT id, y, x, cy, cx, has_street, has_number FROM eligible
        JOIN (SELECT DISTINCT cy, cx FROM seeds)
          ON floor(y*200) = cy AND floor(x*200) = cx
    """).fetchall():
        shapes[str(key)] = (street, number)
        points[cy, cx].append((str(key), lat, lon))
    db.close()
    cases = [nearest(y + offset, x, points[cy, cx])
             for _, y, x, cy, cx in seeds for offset in (0, 0.000072)]
    for case in cases:
        case["shapes"] = {key: shapes[key] for key in case["ids"]}
    (work / "reference.json").write_text(json.dumps(dict(kept=kept, cases=cases)))
    print(f"COVERAGE source={total} eligible={kept} excluded={total-kept} "
          f"countries={countries} queries={len(cases)} sample_countries={len({s[0] for s in seeds})}")


def numbers(work, expected, all_points=False, extents=False):
    # Keep one sorted run at a time, avoiding a second global, uncompressed copy.
    index = work / "index"
    index.mkdir()
    command = [sys.executable, HERE / "proto_export_addresses.py",
               "--source", work / "source/*.parquet", "--output", "-",
               "--temp", work / "sort", "--threads", "4", "--memory", "6GB",
               "--run-rows", "20000000"]
    if all_points:
        command.append("--all-points")
    if extents:
        command.append("--postal-aliases")
    with subprocess.Popen(command, stdout=subprocess.PIPE) as producer:
        try:
            subprocess.run([BIN / "proto-numbers", *(["--block-extents"] if extents else []),
                            "/dev/stdin", work / "streets.tsv",
                            index / "numbers.bin", work / "postcodes.tsv", work / "street-postcodes.tsv",
                            str(expected)],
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
    if address.get("id") not in case["ids"]:
        return False
    street, number = case["shapes"][address["id"]]
    return (address["layer"] == "address"
            and address["type"] == ("house" if number else "address")
            and bool(address.get("street")) == street and bool(address.get("housenumber")) == number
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
    kinds = Counter()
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
            else:
                key = body["features"][0]["id"]
                kinds[tuple(case["shapes"][key])] += 1
    for (street, number), n in sorted(kinds.items()):
        print(f"CHECK street={street} number={number} correct={n}")
    reads.sort()
    print(f"CHECK reverse_queries={len(reads)} wrong={wrong} reads_p50={reads[len(reads)//2]} "
          f"reads_p95={reads[math.ceil(0.95*len(reads))-1]}")
    if wrong:
        raise ValueError("reverse answers differ from source")


if __name__ == "__main__":
    release, folder, step, mode = sys.argv[1:]
    all_points = mode == "addresses-all"
    work = Path(folder)
    if step == "fetch":
        fetch(release, work)
    elif step == "reference":
        reference(work, all_points=all_points)
    elif step == "numbers":
        numbers(work, json.loads((work / "reference.json").read_text())["kept"], all_points)
    elif step == "stamp":
        stamp(release, work)
    else:
        {"index": build, "check": check}[step](work)
