#!/usr/bin/env python3
"""Project named Overture road segments to street rows for the search-index prototype.

PROTOTYPE input stage for crates/geocoder-proto. A road is many segments; a
person searches for the street. Segments are grouped by name within a 0.05
degree tile (about 5 km), and each group becomes one row carrying the id and
midpoint of its longest segment, so the result points at a real segment that
can be opened. proto_stamp_divisions.py later merges the groups of one name
that fall in the same locality.

13 fields: id, name, '', class, '', '', '', prominence, lat, lon, segments,
'', 'street'. `class` is the group's most common road class. `prominence`
follows the class (motorway 200 ... residential 120), plus up to 20 for the
number of segments.

Usage:
  python scripts/proto_project_streets.py --release 2026-11-18.0 \
      --output /mnt/share/overture-local/proto/streets-2026-11-18.0.tsv
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import duckdb

CLASS_PROMINENCE = {
    "motorway": 200, "trunk": 190, "primary": 180, "secondary": 165, "tertiary": 150,
    "residential": 120, "living_street": 115, "unclassified": 115, "pedestrian": 115,
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--memory-limit", default="24GB")
    parser.add_argument("--threads", type=int, default=16)
    args = parser.parse_args()

    source = f"{args.local_root}/{args.release}/theme=transportation/type=segment/*.parquet"
    connection = duckdb.connect()
    connection.execute(f"SET memory_limit='{args.memory_limit}'")
    connection.execute(f"SET threads={args.threads}")
    connection.execute("SET preserve_insertion_order=false")
    connection.execute(f"SET temp_directory='{args.output.parent}/duckdb-tmp'")
    connection.execute("CREATE TEMP TABLE prior(class VARCHAR, rank INTEGER)")
    connection.executemany("INSERT INTO prior VALUES (?, ?)", list(CLASS_PROMINENCE.items()))
    started = time.time()
    connection.execute(f"""
        COPY (
            WITH segment AS (
                SELECT id,
                       regexp_replace(names."primary", '[\\t\\n\\r|]+', ' ', 'g') AS name,
                       coalesce(class, 'unknown') AS class,
                       (bbox.xmin + bbox.xmax) / 2 AS lon,
                       (bbox.ymin + bbox.ymax) / 2 AS lat,
                       (bbox.xmax - bbox.xmin) + (bbox.ymax - bbox.ymin) AS extent
                FROM read_parquet('{source}')
                WHERE subtype = 'road' AND names."primary" IS NOT NULL
                  AND length(trim(names."primary")) > 0 AND bbox.xmin IS NOT NULL
            ), street AS (
                SELECT arg_max(id, extent) AS id, arg_max(name, extent) AS name,
                       mode(class) AS class, arg_max(lat, extent) AS lat,
                       arg_max(lon, extent) AS lon, count(*) AS segments
                FROM segment
                GROUP BY lower(name), floor(lon / 0.05), floor(lat / 0.05)
            )
            SELECT street.id, street.name, '', street.class, '', '', '',
                   least(254, coalesce(prior.rank, 100)
                              + least(20, 4 * log2(street.segments)))::INTEGER,
                   round(street.lat, 7), round(street.lon, 7), least(street.segments, 255),
                   '', 'street'
            FROM street LEFT JOIN prior USING (class)
        ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
    """)
    print(f"wrote {args.output} in {time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
