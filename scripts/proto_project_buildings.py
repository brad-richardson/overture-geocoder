#!/usr/bin/env python3
"""Project named Overture buildings to rows for the search-index prototype.

PROTOTYPE input stage for crates/geocoder-proto. Reads the extract of named
buildings (id, name, name_en, subtype, class, lon, lat, height, num_floors)
that this script's --download mode pulls from the public Overture release;
only about one building in a few hundred has a name, so the full theme is
never stored locally.

13 fields: id, name, '', class-or-subtype, '', '', '', prominence, lat, lon, 0,
english name (if different), 'building'. Prominence is 110, plus up to 40 for
height (a named tower is likelier to be searched for than a named shed).

Usage:
  python scripts/proto_project_buildings.py --release 2026-12-16.0 --download
  python scripts/proto_project_buildings.py --release 2026-12-16.0 \
      --output /mnt/share/overture-local/proto/buildings-2026-12-16.0.tsv
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import duckdb


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--extract-root", type=Path,
                        default=Path("/mnt/share/overture-local/proto/src"))
    parser.add_argument("--download", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    extract = args.extract_root / f"named-buildings-{args.release}.parquet"
    db = duckdb.connect()
    db.execute("SET preserve_insertion_order=false")
    started = time.time()
    if args.download:
        db.execute("INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8")
        db.execute("SET threads=16; SET memory_limit='12GB'")
        db.execute(f"""
            COPY (
                SELECT id, names."primary" AS name, names.common['en'] AS name_en,
                       subtype, class,
                       round((bbox.xmin + bbox.xmax) / 2, 7) AS lon,
                       round((bbox.ymin + bbox.ymax) / 2, 7) AS lat, height, num_floors
                FROM read_parquet('s3://overturemaps-us-west-2/release/{args.release}'
                                  '/theme=buildings/type=building/*.parquet')
                WHERE names."primary" IS NOT NULL
            ) TO '{extract}' (FORMAT PARQUET, COMPRESSION ZSTD)
        """)
        print(f"extracted {extract} in {time.time() - started:.0f}s", flush=True)
    if args.output:
        clean = "regexp_replace(coalesce({}, ''), '[\\t\\n\\r|]+', ' ', 'g')"
        db.execute(f"""
            COPY (
                SELECT id, {clean.format('name')}, '',
                       coalesce(class, subtype, 'building'), '', '', '',
                       (110 + least(40, coalesce(height, num_floors * 3, 0) / 5))::INTEGER,
                       lat, lon, 0,
                       CASE WHEN name_en <> name THEN {clean.format('name_en')} ELSE '' END,
                       'building'
                FROM read_parquet('{extract}')
                WHERE length(trim(name)) > 0 AND lat IS NOT NULL
            ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
        """)
        print(f"wrote {args.output} in {time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
