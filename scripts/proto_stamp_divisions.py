#!/usr/bin/env python3
"""Stamp prototype index rows with the divisions that contain them.

PROTOTYPE input stage for crates/geocoder-proto. Takes rows written by
proto_project_places.py / proto_project_streets.py / proto_project_buildings.py
and adds a 14th field: the short ids (first 8 hex digits of the GERS id) of
every division whose area contains the row's point, plus the ancestors of the
smallest one. "Main St, Stoneham MA" is then answered by finding the division
and filtering on containment, instead of hoping the feature's own address
text spells the city the same way. Roads and buildings have no address text
at all, so for them this is the only way.

Containment is tested against land areas of localities, local admins,
and neighbourhoods; a point in none of those falls back to counties, then to
regions.
Outlines are simplified to about 100 m: at 10 m the UK alone needed 42 GB per
million points. Rows with no
locality/region/country text of their own (streets, buildings) also get those
display fields from the smallest containing locality.

Three modes, driven by scripts/proto_stamp_all.sh:

  --prepare       write the simplified outlines once, to --cache
  --shard FILE    stamp one file of rows -> --output (15 fields; the last is
                  the row's home division, used only by --finish)
  --finish FILE   drop the 15th field -> --output; with --merge-streets, rows
                  of one name in one locality are merged into the one with
                  the most segments (the tile grouping upstream splits a
                  street that crosses a tile edge)

Each shard is its own process on purpose: DuckDB's spatial join held about
9 KB per point and did not release it between statements (measured on 1.5),
so one process over 97M points is killed by the OOM guard however the work
is chunked inside it.
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import duckdb

COLUMNS = ", ".join(f"'c{index}': 'VARCHAR'" for index in range(13))
LOCAL = "('locality', 'localadmin', 'county', 'neighborhood', 'macrohood', 'microhood')"


def read_rows(path: Path, extra: str = "") -> str:
    columns = COLUMNS + extra
    return (f"read_csv('{path}', delim='\t', header=false, quote='', escape='', "
            f"columns={{{columns}}}, null_padding=true, auto_detect=false)")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release")
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--shard", type=Path)
    parser.add_argument("--finish", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--merge-streets", action="store_true")
    parser.add_argument("--memory-limit", default="12GB")
    parser.add_argument("--threads", type=int, default=16)
    args = parser.parse_args()

    db = duckdb.connect()
    db.execute("LOAD spatial")
    db.execute(f"SET memory_limit='{args.memory_limit}'")
    db.execute(f"SET threads={args.threads}")
    db.execute("SET preserve_insertion_order=false")
    args.cache.mkdir(parents=True, exist_ok=True)
    db.execute(f"SET temp_directory='{args.cache}/tmp'")
    started = time.time()

    if args.prepare:
        base = f"{args.local_root}/{args.release}/theme=divisions"
        db.execute(f"""
            COPY (
                SELECT division_id, subtype, ST_Area(geometry) AS size,
                       ST_AsWKB(ST_SimplifyPreserveTopology(geometry, 0.001)) AS wkb
                FROM read_parquet('{base}/type=division_area/*.parquet')
                WHERE is_land AND subtype IN {LOCAL}
            ) TO '{args.cache}/area.parquet' (FORMAT PARQUET)
        """)
        db.execute(f"""
            COPY (
                SELECT division_id,
                       ST_AsWKB(ST_SimplifyPreserveTopology(geometry, 0.001)) AS wkb
                FROM read_parquet('{base}/type=division_area/*.parquet')
                WHERE is_land AND subtype = 'region'
            ) TO '{args.cache}/region.parquet' (FORMAT PARQUET)
        """)
        db.execute(f"""
            COPY (
                SELECT id, names."primary" AS name, country, region,
                       array_to_string(
                           list_transform(hierarchies[1], lambda a: a.division_id[1:8]), ' ') AS chain
                FROM read_parquet('{base}/type=division/*.parquet')
            ) TO '{args.cache}/division.parquet' (FORMAT PARQUET)
        """)
        print(f"outlines prepared in {time.time() - started:.0f}s", flush=True)
        return 0

    if args.finish:
        merge = ""
        if args.merge_streets:
            merge = """
                QUALIFY c13 IS NULL OR c13 = '' OR row_number() OVER (
                    PARTITION BY lower(c1), c14 ORDER BY c10::INTEGER DESC, c0) = 1"""
        rows = read_rows(args.finish, ", 'c13': 'VARCHAR', 'c14': 'VARCHAR'")
        db.execute(f"""
            COPY (
                SELECT c0, c1, coalesce(c2, ''), coalesce(c3, ''), coalesce(c4, ''),
                       coalesce(c5, ''), coalesce(c6, ''), c7, c8, c9, c10,
                       coalesce(c11, ''), coalesce(c12, 'poi'), coalesce(c13, '')
                FROM {rows}
                {merge}
            ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
        """)
        print(f"wrote {args.output} in {time.time() - started:.0f}s", flush=True)
        return 0

    db.execute(f"""
        CREATE TABLE area AS
        SELECT division_id, subtype, size, ST_GeomFromWKB(wkb) AS geometry
        FROM read_parquet('{args.cache}/area.parquet')
    """)
    db.execute(f"""
        CREATE TABLE region_area AS
        SELECT division_id, ST_GeomFromWKB(wkb) AS geometry
        FROM read_parquet('{args.cache}/region.parquet')
    """)
    db.execute(f"CREATE TABLE division AS FROM read_parquet('{args.cache}/division.parquet')")
    db.execute(f"CREATE TABLE r AS SELECT row_number() OVER () AS n, * FROM {read_rows(args.shard)}")
    # Ties are settled the same way on every run
    # (docs/plans/2026-12-24-v2-tie-rules.md): of areas of equal size the
    # one with the lesser id; the containers in the order of their ids.
    db.execute("""
        CREATE TABLE stamp AS
        SELECT r.n,
               arg_min(area.division_id, struct_pack(s := area.size, i := area.division_id)) AS smallest,
               arg_min(area.division_id, struct_pack(s := area.size, i := area.division_id))
                 FILTER (area.subtype IN ('locality', 'localadmin')) AS town,
               string_agg(area.division_id[1:8], ' ' ORDER BY area.division_id) AS containers
        FROM r JOIN (SELECT * FROM area WHERE subtype <> 'county') area
          ON ST_Contains(area.geometry, ST_Point(r.c9::DOUBLE, r.c8::DOUBLE))
        GROUP BY r.n
    """)
    # Counties only for points in no locality or neighbourhood: a locality's
    # ancestry already names its county, and testing every point against
    # county outlines was 97% of the join's time in the UK.
    db.execute("""
        INSERT INTO stamp
        SELECT rest.n, arg_min(area.division_id, struct_pack(s := area.size, i := area.division_id)), NULL,
               string_agg(area.division_id[1:8], ' ' ORDER BY area.division_id)
        FROM (SELECT * FROM r ANTI JOIN stamp USING (n)) rest
        JOIN (SELECT * FROM area WHERE subtype = 'county') area
          ON ST_Contains(area.geometry, ST_Point(rest.c9::DOUBLE, rest.c8::DOUBLE))
        GROUP BY rest.n
    """)
    db.execute("""
        INSERT INTO stamp
        SELECT rest.n, min(region_area.division_id), NULL, NULL
        FROM (SELECT * FROM r ANTI JOIN stamp USING (n)) rest
        JOIN region_area
          ON ST_Contains(region_area.geometry, ST_Point(rest.c9::DOUBLE, rest.c8::DOUBLE))
        GROUP BY rest.n
    """)
    db.execute(f"""
        COPY (
            SELECT r.c0, r.c1, coalesce(r.c2, ''), coalesce(r.c3, ''),
                   CASE WHEN coalesce(r.c4, '') = '' AND coalesce(r.c12, 'poi') <> 'poi'
                        THEN coalesce(regexp_replace(town.name, '[\\t\\n\\r]+', ' ', 'g'), '')
                        ELSE coalesce(r.c4, '') END,
                   coalesce(nullif(r.c5, ''), smallest.region, ''),
                   coalesce(nullif(r.c6, ''), smallest.country, ''),
                   r.c7, r.c8, r.c9, r.c10, coalesce(r.c11, ''), coalesce(r.c12, 'poi'),
                   trim(concat_ws(' ', smallest.chain, stamp.containers)),
                   coalesce(stamp.town, stamp.smallest, '')
            FROM r
            LEFT JOIN stamp ON stamp.n = r.n
            LEFT JOIN division smallest ON smallest.id = stamp.smallest
            LEFT JOIN division town ON town.id = stamp.town
        ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
    """)
    located = db.execute("SELECT count(*) FROM stamp").fetchone()[0]
    total = db.execute("SELECT count(*) FROM r").fetchone()[0]
    print(f"{args.shard.name}: {located:,} of {total:,} inside a division, "
          f"{time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
