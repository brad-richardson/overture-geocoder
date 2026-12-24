#!/usr/bin/env python3
"""PROTOTYPE: copy one box of a public Overture release into a local folder
laid out like the release, so the proto_project_* and proto_stamp_* scripts
run on it unchanged (--local-root <out>).

Reads s3://overturemaps-us-west-2 without credentials. What is copied:
places, addresses and road segments whose box starts inside the box given;
division areas that touch it; every division (they are points and names, and
a division's ancestors lie outside any box); named buildings inside it, as
the extract proto_project_buildings.py reads.

The copy is made in parts: one local file per source file, holding only the
columns the build reads, so a stage can be run and its part of the release
dropped before the next is fetched (--only), and an interrupted fetch goes
on where it stopped.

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
    parser.add_argument("--whole", action="store_true",
                        help="keep every column instead of those the build reads")
    parser.add_argument("--only", action="append",
                        help="fetch only this part (theme=.../type=..., or named-buildings); "
                             "may be given more than once")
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
    # Per part: the filter, and the columns the build reads. A part is
    # fetched one source file at a time and only with these columns, so
    # what is on disk is what the next stage needs and no more: road
    # segments without their geometry are a small part of what the release
    # stores. `--whole` keeps every column (as before this was in parts).
    parts = [
        ("theme=places/type=place", inside,
         "id, names, brand, taxonomy, basic_category, addresses, bbox, websites, socials, "
         "phones, sources, operating_status"),
        ("theme=addresses/type=address", inside,
         "id, country, address_levels, postal_city, postcode, street, number, unit, geometry, bbox"),
        ("theme=transportation/type=segment",
         inside + " AND subtype = 'road' AND names.\"primary\" IS NOT NULL",
         "id, names, class, subtype, bbox"),
        ("theme=divisions/type=division_area", touches, "*"),
        ("theme=divisions/type=division", "true", "*"),
    ]
    only = set(args.only or [])
    for part, where, columns in parts:
        if only and part not in only:
            continue
        started = time.time()
        target = args.out / args.release / part
        target.mkdir(parents=True, exist_ok=True)
        files = [row[0] for row in db.execute(
            f"SELECT file FROM glob('{source}/{part}/*.parquet') ORDER BY file").fetchall()]
        if not files:
            raise SystemExit(f"error: {part} has no files under release {args.release}")
        rows = 0
        for number, file in enumerate(files):
            final = target / f"part-{number:05d}.parquet"
            # An interrupted fetch goes on where it stopped.
            if final.exists() or final.with_suffix(".none").exists():
                continue
            unfinished = target / f"part-{number:05d}.tmp"
            count = db.execute(f"""
                COPY (SELECT {"*" if args.whole else columns} FROM read_parquet('{file}')
                      WHERE {where})
                TO '{unfinished}' (FORMAT PARQUET, COMPRESSION ZSTD)
            """).fetchone()[0]
            rows += count
            if count == 0:
                # Nothing of this file is in the box. An empty part is not
                # kept: written without a row it loses the geometry type,
                # and a reader takes its columns from the first file.
                unfinished.rename(target / "empty.tmp")
                final.with_suffix(".none").touch()
            else:
                unfinished.rename(final)
        if not list(target.glob("part-*.parquet")):
            # Nothing at all in the box: one empty part, so that a reader
            # finds the columns.
            (target / "empty.tmp").rename(target / "part-00000.parquet")
        (target / "empty.tmp").unlink(missing_ok=True)
        size = sum(file.stat().st_size for file in target.glob("part-*.parquet")) / 1e6
        print(f"{part}: {len(files)} source files, {rows:,} rows, {size:,.0f} MB, "
              f"{time.time() - started:.0f}s", flush=True)
    if only and "named-buildings" not in only:
        return 0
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
