#!/usr/bin/env python3
"""PROTOTYPE (v10): every named row of the base theme's water, land, land_use
and infrastructure types, as small parquet files: id, type, subtype, class,
name, other names, wikidata id, box. No geometry is kept.

Reads Overture's public bucket; needs no credentials.

Usage:
  scripts/proto_fetch_base.py --release 2026-12-16.0 --output-dir base/ \
      [--box xmin,ymin,xmax,ymax ...]
"""
from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

import duckdb

TYPES = ("water", "land", "land_use", "infrastructure")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--box", action="append", default=[], help="xmin,ymin,xmax,ymax; may repeat")
    parser.add_argument("--memory-limit", default="6GB")
    parser.add_argument("--threads", type=int, default=6)
    args = parser.parse_args()
    args.output_dir.mkdir(parents=True, exist_ok=True)
    db = duckdb.connect()
    db.execute(
        "INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8; "
        f"SET threads={args.threads}; SET memory_limit='{args.memory_limit}'"
    )
    where = 'names."primary" IS NOT NULL'
    if args.box:
        boxes = []
        for box in args.box:
            xmin, ymin, xmax, ymax = (float(part) for part in box.split(","))
            boxes.append(
                f"(bbox.xmax >= {xmin} AND bbox.xmin <= {xmax} AND bbox.ymax >= {ymin} AND bbox.ymin <= {ymax})"
            )
        where += f" AND ({' OR '.join(boxes)})"
    source = f"s3://overturemaps-us-west-2/release/{args.release}/theme=base"
    for kind in TYPES:
        started = time.time()
        target = args.output_dir / f"{kind}.parquet"
        db.execute(f"""
            COPY (
                SELECT id, '{kind}' AS type, subtype, class, names."primary" AS name,
                       names.common AS common, wikidata,
                       bbox.xmin AS xmin, bbox.xmax AS xmax, bbox.ymin AS ymin, bbox.ymax AS ymax
                FROM read_parquet('{source}/type={kind}/*.parquet')
                WHERE {where}
            ) TO '{target}.part' (FORMAT PARQUET, COMPRESSION ZSTD)
        """)
        Path(f"{target}.part").rename(target)
        rows = db.sql(f"SELECT count(*) FROM '{target}'").fetchall()[0][0]
        print(f"{kind}: {rows:,} named rows in {time.time() - started:.0f}s", file=sys.stderr, flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
