"""Measure credential-free world projection and indexing on disposable runners.

File partitioning is only valid for projections that do not group across files.
Streets and base stay together. This does not publish a linked, stamped index.
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
BIN = HERE.parent / "crates/target/release"
PARTS = 8


def plan(request, message):
    allowed = ["streets", "base", "divisions"]
    allowed.extend(f"{theme}-{i}" for theme in ("places", "buildings") for i in range(PARTS))
    if not request:
        request = next((line.removeprefix("World trial:").strip()
                        for line in message.splitlines() if line.startswith("World trial:")), "")
    if request == "all":
        return allowed
    parts = request.split()
    if not parts or not set(parts) <= set(allowed) or len(parts) != len(set(parts)):
        raise ValueError(f"expected all or distinct parts from {allowed}")
    return parts


def select_files(files, part):
    if part not in range(PARTS) or len(files) < PARTS or len(set(files)) != len(files):
        raise ValueError("need a distinct, non-empty file list for every runner")
    return sorted(files)[part::PARTS]


def fetch_partition(release, root, theme, part):
    import duckdb

    suffix = {"places": "theme=places/type=place", "buildings": "theme=buildings/type=building"}[theme]
    db = duckdb.connect()
    db.execute("INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8")
    db.execute("SET threads=4; SET memory_limit='6GB'; SET preserve_insertion_order=false")
    src = f"s3://overturemaps-us-west-2/release/{release}/{suffix}/*.parquet"
    files = sorted(row[0] for row in db.execute("SELECT file FROM glob(?)", [src]).fetchall())
    chosen = select_files(files, part)
    digest = hashlib.sha256("\n".join(files).encode()).hexdigest()
    print(f"COVERAGE {part}/{PARTS} files={len(chosen)}/{len(files)} listing={digest}")
    if theme == "buildings":
        # Same columns and calculation as proto_fetch_area, with no regional filter.
        output = root / f"named-buildings-{release}.parquet"
        db.execute("""
            COPY (
                SELECT id, names."primary" AS name, names.common['en'] AS name_en, subtype, class,
                       round((bbox.xmin + bbox.xmax) / 2, 7) AS lon,
                       round((bbox.ymin + bbox.ymax) / 2, 7) AS lat, height, num_floors
                FROM read_parquet(?) WHERE names."primary" IS NOT NULL
            ) TO ? (FORMAT PARQUET, COMPRESSION ZSTD)
        """, [chosen, str(output)])
    else:
        dest = root / release / suffix
        dest.mkdir(parents=True)
        for i, file in enumerate(chosen):
            db.execute("""
                COPY (SELECT id, names, brand, taxonomy, basic_category, addresses, bbox,
                             websites, socials, phones, sources, operating_status
                      FROM read_parquet(?))
                TO ? (FORMAT PARQUET, COMPRESSION ZSTD)
            """, [file, str(dest / f"{i}.parquet")])
    db.close()


def check(index, expected):
    meta = json.loads((index / "meta.json").read_text())
    if not expected or meta["records"] != expected:
        raise ValueError(f"projected {expected} rows, loaded {meta['records']}")
    url = "http://127.0.0.1:8790"
    server = subprocess.Popen([BIN / "geocoder-local", "--index", index, "--listen", "127.0.0.1:8790"])
    try:
        for _ in range(60):
            if server.poll() is not None:
                raise RuntimeError("local server stopped")
            try:
                with urllib.request.urlopen(url + "/health", timeout=2):
                    break
            except OSError:
                time.sleep(1)
        else:
            raise RuntimeError("no health response")
        # Exercise actual lookup against IDs in this shard, even when the
        # sample contains common names or rows without searchable tokens.
        hits = 0
        with (index / "records.bin").open() as records:
            for _ in range(32):
                row = records.readline().rstrip("\n").split("\t")
                if len(row) < 11:
                    break
                query = urllib.parse.urlencode(dict(q=row[1], proximity=f"{row[9]},{row[8]}",
                                                     limit=6, autocomplete="false"))
                with urllib.request.urlopen(url + "/v2/forward?" + query, timeout=15) as response:
                    results = json.load(response)["features"]
                hits += any(f.get("id") in (row[0], row[0].removeprefix("base:")) for f in results)
        print(f"CHECK records={expected} postings={meta['postings']} sample_hits={hits}")
        if not hits:
            raise RuntimeError("none of the sampled records was searchable")
    finally:
        server.terminate()
        server.wait(timeout=10)


def run(release, part, work):
    work.mkdir()
    root = work / "source"
    root.mkdir()
    rows = work / "rows.tsv"
    index = work / "index"
    limits = ["--threads", "4", "--memory-limit", "6GB"]

    def stage(label, *cmd):
        subprocess.run(["/usr/bin/time", "-f", f"STAGE {label} %e s peak RSS %M KiB", *cmd], check=True)

    theme, _, number = part.partition("-")
    args = ["--release", release, "--local-root", root, *limits]
    if theme in ("places", "buildings"):
        stage("fetch", sys.executable, "-u", __file__, "partition", release, root, theme, number)
        if theme == "buildings":
            args = ["--release", release, "--extract-root", root]
    elif theme == "base":
        stage("fetch", sys.executable, HERE / "proto_fetch_base.py", "--release", release,
              "--output-dir", root, *limits)
        args = ["--base-dir", root, *limits]
    else:
        sources = {"streets": ["theme=transportation/type=segment"],
                   "divisions": ["theme=divisions/type=division", "theme=divisions/type=division_area"]}
        stage("fetch", sys.executable, HERE / "proto_fetch_area.py", "--release", release,
              "--out", root, "--bbox", "-180", "-90", "180", "90", *limits,
              *(arg for src in sources[theme] for arg in ("--only", src)))
    stage("project", sys.executable, HERE / f"proto_project_{theme}.py", *args, "--output", rows)
    shutil.rmtree(root)
    expected = int(subprocess.check_output(["wc", "-l", rows]).split()[0])
    print(f"COVERAGE rows={expected} bytes={rows.stat().st_size}")
    stage("index", BIN / "proto-build", "--drop-input", rows, index)
    check(index, expected)


def measure(work, done):
    initial = low = shutil.disk_usage(work.parent).free
    while True:
        low = min(low, shutil.disk_usage(work.parent).free)
        if done.wait(2):
            print(f"PRESSURE disk_used_MiB={(initial-low)//2**20} min_free_MiB={low//2**20}")
            return


if __name__ == "__main__":
    if sys.argv[1] == "plan":
        print(json.dumps(plan(os.getenv("PARTS"), os.getenv("PUSH_MESSAGE", ""))))
    elif sys.argv[1] == "partition":
        fetch_partition(sys.argv[2], Path(sys.argv[3]), sys.argv[4], int(sys.argv[5]))
    else:
        work = Path(sys.argv[3])
        done = threading.Event()
        monitor = threading.Thread(target=measure, args=(work, done))
        monitor.start()
        try:
            run(sys.argv[1], sys.argv[2], work)
        finally:
            done.set()
            monitor.join()
