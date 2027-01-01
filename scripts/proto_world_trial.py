"""Measure credential-free world projection and indexing on disposable runners.

Only places and buildings can be partitioned before the integrated join.
The integrated-split profile includes suggestions, reverse and manifest checks.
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
from contextlib import contextmanager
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
    if request in ("integrated", "integrated-reverse", "integrated-split", "audit", "context", "combined", "addresses", "addresses-all"):
        return [request]
    if request == "all":
        return allowed
    parts = request.split()
    if not parts or not set(parts) <= set(allowed) or len(parts) != len(set(parts)):
        raise ValueError(f"expected integrated, integrated-reverse, integrated-split, audit, context, addresses, addresses-all, combined, all or distinct parts from {allowed}")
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


def submitted_checks(url, work):
    """Score the same frozen name sample as the local comparison on the new build."""
    cases = work / "submitted.json"
    output = work / "scores.json"
    with cases.open("w") as f:
        subprocess.run([sys.executable, HERE / "proto_make_submitted_cases.py"], stdout=f, check=True)
    stage("submitted", sys.executable, HERE / "proto_run_fair_typeahead.py",
          cases, url, output, "autocomplete=false")
    rows = json.loads(output.read_text())
    expected = json.loads(cases.read_text())["cases"]
    if not rows or [x["id"] for x in rows] != [c["id"] for c in expected]:
        raise ValueError("incomplete submitted-name replay")
    if any("error" in x for x in rows):
        raise ValueError("submitted-name request failed")
    hits = sum(bool(x["rank"]) for x in rows)
    first = sum(x["rank"] == 1 for x in rows)
    print(f"CHECK submitted={len(rows)} first={first} in_ten={hits} reads={sum(x['reads'] for x in rows)}")


@contextmanager
def local_server(index):
    url = "http://127.0.0.1:8790"
    server = subprocess.Popen([BIN / "geocoder-local", "--index", index, "--listen", "127.0.0.1:8790", "--id-index", ""])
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
        yield url
    finally:
        server.terminate()
        server.wait(timeout=10)


def check(index, expected, combined=False):
    meta = json.loads((index / "meta.json").read_text())
    if not expected or meta["records"] != expected:
        raise ValueError(f"projected {expected} rows, loaded {meta['records']}")
    with local_server(index) as url:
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
        if combined:
            stage("queries", sys.executable, HERE / "proto_trial_checks.py", url, "--no-addresses")
            submitted_checks(url, index.parent)


LIMITS = ["--threads", "4", "--memory-limit", "6GB"]


def stage(label, *cmd):
    print(f"START {label}", flush=True)
    fmt = f"STAGE {label} %e s peak RSS %M KiB cpu=%P user=%U sys=%S status=%x"
    subprocess.run(["/usr/bin/time", "-f", fmt, *cmd], check=True)


def project(release, part, work, prepare=False):
    root = work / "source"
    root.mkdir()
    rows = work / "raw.tsv"
    theme, _, number = part.partition("-")
    args = ["--release", release, "--local-root", root, *LIMITS]
    if theme in ("places", "buildings"):
        stage("fetch", sys.executable, "-u", __file__, "partition", release, root, theme, number)
        if theme == "buildings":
            args = ["--release", release, "--extract-root", root]
    elif theme == "base":
        stage("fetch", sys.executable, HERE / "proto_fetch_base.py", "--release", release,
              "--output-dir", root, *LIMITS)
        args = ["--base-dir", root, *LIMITS]
    else:
        sources = {"streets": ["theme=transportation/type=segment"],
                   "divisions": ["theme=divisions/type=division", "theme=divisions/type=division_area"]}
        stage("fetch", sys.executable, HERE / "proto_fetch_area.py", "--release", release,
              "--out", root, "--bbox", "-180", "-90", "180", "90", *LIMITS,
              *(arg for src in sources[theme] for arg in ("--only", src)))
    stage("project", sys.executable, HERE / f"proto_project_{theme}.py", *args, "--output", rows)
    if prepare:
        stage("outlines", sys.executable, HERE / "proto_stamp_divisions.py", "--prepare",
              "--cache", work / "stamp-cache", "--local-root", root, "--release", release, *LIMITS)
    shutil.rmtree(root)
    return rows


def count(rows):
    n = int(subprocess.check_output(["wc", "-l", rows]).split()[0])
    if not n:
        raise ValueError(f"empty projection: {rows}")
    return n


def append_rows(src, dest):
    with src.open("rb") as f, dest.open("ab") as out:
        shutil.copyfileobj(f, out, length=4 << 20)
    src.unlink()


def combine(release, theme, work):
    # Only keep one source partition on disk. Streets must finish together:
    # the same name can cross both source files and tile boundaries.
    rows = work / "rows.tsv"
    buildings = work / "buildings.tsv"
    if theme == "divisions":
        work.mkdir(exist_ok=True)
        project(release, theme, work, prepare=True).rename(rows)
        print(f"COVERAGE divisions rows={count(rows)}")
        return
    if theme not in ("streets", "base", "buildings", "places"):
        raise ValueError(theme)
    parts = ([f"{theme}-{i}" for i in range(PARTS)]
             if theme in ("places", "buildings") else [theme])
    for part in parts:
        raw = project(release, part, work)
        n = count(raw)
        stamped = work / "stamped.tsv"
        stage("stamp", "env", f"PYTHON={sys.executable}", f"STAMP_ARGS={' '.join(LIMITS)}",
              "bash", HERE / "proto_stamp_all.sh", release, raw, stamped,
              *(["--merge-streets"] if theme == "streets" else []))
        raw.unlink()
        if theme == "places":
            joined = work / "joined.tsv"
            stage("aliases", sys.executable, HERE / "proto_join_building_names.py",
                  buildings, stamped, joined)
            stamped.unlink()
            stamped = joined
        final = count(stamped)
        if final > n or (theme != "streets" and final != n):
            raise ValueError(f"{part}: {n} projected rows became {final}")
        print(f"COVERAGE {part} raw={n} rows={final} bytes={stamped.stat().st_size}")
        append_rows(stamped, buildings if theme == "buildings" else rows)
    if theme == "places":
        append_rows(buildings, rows)
        shutil.rmtree(work / "stamp-cache")


def run(release, part, work, step=None):
    if part in ("integrated", "integrated-reverse", "integrated-split"):
        flags = ["env", "SNAPPY_RECORDS=1", "WITH_REVERSE=1"] if part != "integrated" else []
        if part == "integrated-split":
            flags.append("SPLIT_SEARCH=1")
        stage(f"{part}-{step}", *flags, sys.executable, "-u", "-m", "scripts.proto_integrated",
              release, work, step)
        return
    if part in ("addresses", "addresses-all"):
        stage(f"addresses-{step}", sys.executable, "-u", "-m", "scripts.proto_address_trial",
              release, work, step, part)
        return
    combined = part == "combined"
    if combined and step != "index":
        combine(release, step, work)
        return
    if combined:
        rows = work / "rows.tsv"
    else:
        work.mkdir()
        rows = project(release, part, work)
    index = work / "index"
    expected = count(rows)
    print(f"COVERAGE rows={expected} bytes={rows.stat().st_size}")
    stage("index", BIN / "proto-build", "--drop-input", rows, index)
    check(index, expected, combined)


def memory():
    # RSS counts reclaimable memory-mapped pages. Also sample how much
    # memory Linux estimates is available without swapping on this runner.
    fields = {}
    for line in Path("/proc/meminfo").read_text().splitlines():
        name, value = line.split(":", 1)
        if name in ("MemAvailable", "SwapTotal", "SwapFree"):
            fields[name] = int(value.split()[0]) // 1024
    return fields["MemAvailable"], fields["SwapTotal"] - fields["SwapFree"]


def measure(work, done, step, outcome):
    started = time.monotonic()
    next_report = started
    initial = low = shutil.disk_usage(work.parent).free
    available, swap = memory()
    while True:
        free, used = memory()
        available = min(available, free)
        swap = max(swap, used)
        low = min(low, shutil.disk_usage(work.parent).free)
        now = time.monotonic()
        if now >= next_report or done.is_set():
            row = dict(step=step, elapsed_s=round(now-started, 1), time=int(time.time()),
                       status=outcome["status"], free_MiB=shutil.disk_usage(work.parent).free >> 20,
                       disk_used_MiB=(initial-low) >> 20, min_free_MiB=low >> 20,
                       min_available_RAM_MiB=available, max_swap_used_MiB=swap)
            print("PRESSURE", " ".join(f"{k}={v}" for k, v in row.items()), flush=True)
            with (work.parent / "pressure.jsonl").open("a") as output:
                print(json.dumps(row), file=output)
            if done.is_set() and row["status"] != "running":
                return
            next_report = now + 60
        done.wait(2)


if __name__ == "__main__":
    if sys.argv[1] == "plan":
        print(json.dumps(plan(os.getenv("PARTS"), os.getenv("PUSH_MESSAGE", ""))))
    elif sys.argv[1] == "partition":
        fetch_partition(sys.argv[2], Path(sys.argv[3]), sys.argv[4], int(sys.argv[5]))
    else:
        work = Path(sys.argv[3])
        done = threading.Event()
        step = sys.argv[4] if len(sys.argv) > 4 else sys.argv[2]
        outcome = {"status": "running"}
        monitor = threading.Thread(target=measure, args=(work, done, step, outcome))
        monitor.start()
        try:
            run(sys.argv[1], sys.argv[2], work, *sys.argv[4:])
            outcome["status"] = "ok"
        except BaseException:
            outcome["status"] = "failed"
            raise
        finally:
            done.set()
            monitor.join()
