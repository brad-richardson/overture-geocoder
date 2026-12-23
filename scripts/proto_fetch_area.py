#!/usr/bin/env python3
"""PROTOTYPE: copy one box of a public Overture release into a local folder
laid out like the release, so the proto_project_* and proto_stamp_* scripts
run on it unchanged (--local-root <out>).

Reads s3://overturemaps-us-west-2 without credentials. What is copied:
places, addresses and road segments whose box starts inside the box given;
division areas that touch it; every division (they are points and names, and
a division's ancestors lie outside any box); named buildings inside it, as
the extract proto_project_buildings.py reads.

Usage:
  python scripts/proto_fetch_area.py --release 2026-12-16.0 \
      --bbox 4.2 51.8 5.4 52.6 --out work/release
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import duckdb


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--bbox", type=float, nargs=4, required=True,
                        metavar=("XMIN", "YMIN", "XMAX", "YMAX"))
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--memory-limit", default="6GB")
    parser.add_argument("--threads", type=int, default=4)
    args = parser.parse_args()
    xmin, ymin, xmax, ymax = args.bbox
    source = f"s3://overturemaps-us-west-2/release/{args.release}"
    db = duckdb.connect()
    db.execute("INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8")
    db.execute(f"SET memory_limit='{args.memory_limit}'; SET threads={args.threads}")
    db.execute("SET preserve_insertion_order=false")
    (args.out / "tmp").mkdir(parents=True, exist_ok=True)
    db.execute(f"SET temp_directory='{args.out}/tmp'")
    inside = f"bbox.xmin BETWEEN {xmin} AND {xmax} AND bbox.ymin BETWEEN {ymin} AND {ymax}"
    touches = (f"bbox.xmax >= {xmin} AND bbox.xmin <= {xmax} "
               f"AND bbox.ymax >= {ymin} AND bbox.ymin <= {ymax}")
    parts = [
        ("theme=places/type=place", inside),
        ("theme=addresses/type=address", inside),
        ("theme=transportation/type=segment", inside + " AND subtype = 'road'"),
        ("theme=divisions/type=division_area", touches),
        ("theme=divisions/type=division", "true"),
    ]
    for part, where in parts:
        started = time.time()
        target = args.out / args.release / part
        target.mkdir(parents=True, exist_ok=True)
        rows = db.execute(f"""
            COPY (SELECT * FROM read_parquet('{source}/{part}/*.parquet') WHERE {where})
            TO '{target}/part-0.parquet' (FORMAT PARQUET, COMPRESSION ZSTD)
        """).fetchone()[0]
        size = (target / "part-0.parquet").stat().st_size / 1e6
        print(f"{part}: {rows:,} rows, {size:,.0f} MB, {time.time() - started:.0f}s", flush=True)
    started = time.time()
    extract = args.out / f"named-buildings-{args.release}.parquet"
    rows = db.execute(f"""
        COPY (
            SELECT id, names."primary" AS name, names.common['en'] AS name_en, subtype, class,
                   round((bbox.xmin + bbox.xmax) / 2, 7) AS lon,
                   round((bbox.ymin + bbox.ymax) / 2, 7) AS lat, height, num_floors
            FROM read_parquet('{source}/theme=buildings/type=building/*.parquet')
            WHERE names."primary" IS NOT NULL AND {inside}
        ) TO '{extract}' (FORMAT PARQUET, COMPRESSION ZSTD)
    """).fetchone()[0]
    print(f"named buildings: {rows:,} rows, {time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
