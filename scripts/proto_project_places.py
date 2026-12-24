#!/usr/bin/env python3
"""Project Overture Places to the flat TSV the search-index prototype builds from.

PROTOTYPE input stage for crates/geocoder-proto. It is deliberately outside
the construction-v1 pipeline (no contract, no digests, no staging): the point
is to test an index layout quickly, not to produce a promotable artifact.

One row per open, named place:

  id, name, brand, category, locality, region, country, prominence_rank,
  lat, lon, signals

`prominence_rank` is the same category prior the production projector uses
(scripts/places_type_prior_v1.py), computed once per distinct category tuple
and joined back. `signals` packs cheap presence bits for ranking experiments:
1 website, 2 social, 4 phone, 8 brand, plus 16 x min(source count, 3).

Tabs and newlines inside text fields are replaced with spaces.

Usage:
  python scripts/proto_project_places.py --release 2026-12-16.0 \
      --output /mnt/share/overture-local/proto/places-2026-12-16.0.tsv
"""
from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

import duckdb

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import places_type_prior_v1 as type_prior  # noqa: E402


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bbox", type=float, nargs=4, metavar=("XMIN", "YMIN", "XMAX", "YMAX"))
    parser.add_argument("--memory-limit", default="8GB")
    parser.add_argument("--threads", type=int, default=8)
    args = parser.parse_args()

    places = f"{args.local_root}/{args.release}/theme=places/type=place/*.parquet"
    connection = duckdb.connect()
    connection.execute(f"SET memory_limit='{args.memory_limit}'")
    connection.execute(f"SET threads={args.threads}")
    connection.execute("SET preserve_insertion_order=false")
    where = ""
    if args.bbox:
        xmin, ymin, xmax, ymax = args.bbox
        where = (f"AND bbox.xmin BETWEEN {xmin} AND {xmax} "
                 f"AND bbox.ymin BETWEEN {ymin} AND {ymax}")

    started = time.time()
    tuples = connection.execute(f"""
        SELECT DISTINCT taxonomy."primary", basic_category,
               taxonomy.alternates, taxonomy.hierarchy
        FROM read_parquet('{places}')
    """).fetchall()
    ranked = [
        (primary, basic, alternates, hierarchy,
         type_prior.prominence_rank(primary, basic, None, alternates, hierarchy))
        for primary, basic, alternates, hierarchy in tuples
    ]
    connection.execute("""
        CREATE TEMP TABLE prior(p VARCHAR, b VARCHAR, a VARCHAR[], h VARCHAR[], rank UTINYINT)
    """)
    connection.executemany("INSERT INTO prior VALUES (?, ?, ?, ?, ?)", ranked)
    print(f"{len(ranked):,} distinct category tuples ranked in {time.time() - started:.0f}s",
          flush=True)

    clean = "regexp_replace(coalesce({}, ''), '[\\t\\n\\r]+', ' ', 'g')"
    connection.execute(f"""
        COPY (
            SELECT s.id,
                   {clean.format('s.names."primary"')} AS name,
                   {clean.format('s.brand.names."primary"')} AS brand,
                   {clean.format('coalesce(s.taxonomy."primary", s.basic_category)')} AS category,
                   {clean.format('s.addresses[1].locality')} AS locality,
                   {clean.format('s.addresses[1].region')} AS region,
                   {clean.format('s.addresses[1].country')} AS country,
                   coalesce(prior.rank, 0) AS prominence_rank,
                   round(s.bbox.ymin, 7) AS lat,
                   round(s.bbox.xmin, 7) AS lon,
                   (CASE WHEN len(coalesce(s.websites, [])) > 0 THEN 1 ELSE 0 END
                    + CASE WHEN len(coalesce(s.socials, [])) > 0 THEN 2 ELSE 0 END
                    + CASE WHEN len(coalesce(s.phones, [])) > 0 THEN 4 ELSE 0 END
                    + CASE WHEN s.brand.names."primary" IS NOT NULL THEN 8 ELSE 0 END
                    + 16 * least(len(coalesce(s.sources, [])), 3)) AS signals
            FROM read_parquet('{places}') s
            LEFT JOIN prior
              ON prior.p IS NOT DISTINCT FROM s.taxonomy."primary"
             AND prior.b IS NOT DISTINCT FROM s.basic_category
             AND prior.a IS NOT DISTINCT FROM s.taxonomy.alternates
             AND prior.h IS NOT DISTINCT FROM s.taxonomy.hierarchy
            WHERE s.names."primary" IS NOT NULL
              AND length(trim(s.names."primary")) > 0
              AND s.bbox.xmin IS NOT NULL
              AND coalesce(s.operating_status, 'open') <> 'permanently_closed'
              {where}
        ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
    """)
    print(f"wrote {args.output} in {time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
