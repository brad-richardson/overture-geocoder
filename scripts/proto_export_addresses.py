#!/usr/bin/env python3
"""PROTOTYPE: export Overture addresses, sorted so one street's house numbers
are adjacent, for `proto-numbers` to fold into street records and a
house-number table.

Output TSV columns: country, region, city, postcode, street, number, unit,
lon, lat, id, optionally a postal city alias. Sorted by (country, region,
city-or-postcode, street, optional postal alias), each
compared case-insensitively, then by street as written, number, unit and
id, so that the order is the same on every run
(docs/plans/2026-12-24-v2-tie-rules.md). Rows without a street or a number
are left out by default. The --all-points reverse experiment includes
these rows without inventing either field.

The sort is done in runs: the rows of one country, or of a range of regions
of a large country, are sorted and appended, in the order of the key. A run
holds at most `--run-rows` rows, so memory and spill are those of one run
and not of the whole theme.
"""

import argparse
import os
import sys
from contextlib import nullcontext
import time

import duckdb


CLEAN = "regexp_replace(trim({}), '[\\t\\n\\r]+', ' ', 'g')"


def locality_columns() -> tuple[str, str]:
    # Some US sources supply only a state code, e.g. [AZ], and put
    # Parker in postal_city. Grouping all of Arizona as one city both
    # conflates streets and prevents matching the written address.
    state_only = """country = 'US' AND len(address_levels) = 1
                    AND regexp_full_match(trim(address_levels[1].value), '[A-Z]{2}')
                    AND trim(postal_city) <> ''"""
    region = f"""CASE WHEN len(address_levels) >= 2 OR ({state_only})
                        THEN coalesce({CLEAN.format("address_levels[1].value")}, '')
                        ELSE '' END"""
    city = f"""coalesce(CASE WHEN {state_only} THEN {CLEAN.format("postal_city")}
                             ELSE {CLEAN.format("address_levels[-1].value")} END,
                        {CLEAN.format("postal_city")}, '')"""
    return region, city


def postal_alias_column() -> str:
    # Split a township street by postal city. No number should inherit a
    # postal name from another part of the same road.
    return f"""CASE WHEN country = 'US' AND len(address_levels) >= 2
                     AND regexp_matches(upper(trim(address_levels[-1].value)), ' (TWP|TOWNSHIP)$')
                     AND lower(trim(postal_city)) <> lower(trim(address_levels[-1].value))
                THEN lower({CLEAN.format("postal_city")}) ELSE '' END"""


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True, help="glob of address parquet files")
    parser.add_argument("--output", required=True, help="TSV path, or - to stream to stdout")
    parser.add_argument("--temp", required=True)
    parser.add_argument("--all-points", action="store_true",
                        help="include incomplete points for the reverse-only trial")
    parser.add_argument("--postal-aliases", action="store_true",
                        help="append a postal city column for split search")
    parser.add_argument("--memory", default="24GB")
    parser.add_argument("--threads", type=int, default=12)
    parser.add_argument("--run-rows", type=int, default=40_000_000,
                        help="the most rows sorted at once")
    args = parser.parse_args()

    started = time.time()
    con = duckdb.connect()
    con.execute("INSTALL spatial; LOAD spatial")
    con.execute(f"SET memory_limit = '{args.memory}'")
    con.execute(f"SET threads = {args.threads}")
    con.execute(f"SET temp_directory = '{args.temp}'")
    con.execute("SET preserve_insertion_order = false")
    region, city = locality_columns()
    alias = f", {postal_alias_column()} AS postal_alias" if args.postal_aliases else ""
    alias_order = "postal_alias," if args.postal_aliases else ""
    kept = "street IS NOT NULL AND number IS NOT NULL AND trim(street) <> '' AND trim(number) <> ''"
    if args.all_points:
        kept = "TRUE"
    # The runs: countries in key order (a row without a country last, as
    # ORDER BY puts it); a country over the limit is cut where its regions
    # change.
    counts = con.execute(f"""
        SELECT country, lower({region}) AS region, count(*)
        FROM read_parquet('{args.source}') WHERE {kept}
        GROUP BY ALL ORDER BY country NULLS LAST, region
    """).fetchall()
    runs = []  # (country, first region, last region, rows)
    for country, low, rows in counts:
        last = runs[-1] if runs else None
        if last and last[0] == country and last[3] + rows <= args.run_rows:
            runs[-1] = (country, last[1], low, last[3] + rows)
        else:
            runs.append((country, low, low, rows))
    stream = args.output == "-"
    part = f"{args.temp if stream else args.output}.run"
    log = sys.stderr if stream else sys.stdout
    written = 0
    with (nullcontext(sys.stdout.buffer) if stream else open(args.output, "wb")) as output:
        for country, low, high, rows in runs:
            con.execute(
                f"""
                COPY (
                    SELECT country,
                           {region} AS region,
                           {city} AS city,
                           coalesce({CLEAN.format("postcode")}, '') AS postcode,
                           {CLEAN.format("street")} AS street,
                           {CLEAN.format("number")} AS number,
                           coalesce({CLEAN.format("unit")}, '') AS unit,
                           round(st_x(geometry), 7) AS lon,
                           round(st_y(geometry), 7) AS lat,
                           id{alias}
                    FROM read_parquet('{args.source}')
                    WHERE {kept} AND country IS NOT DISTINCT FROM ?
                      AND lower({region}) BETWEEN ? AND ?
                    ORDER BY lower(region),
                             CASE WHEN city <> '' THEN lower(city) ELSE postcode END,
                             lower(street), {alias_order} street, number, unit, id
                ) TO '{part}' (FORMAT csv, DELIMITER '\t', HEADER false, QUOTE '')
                """,
                [country, low, high],
            )
            with open(part, "rb") as run:
                while chunk := run.read(1 << 24):
                    output.write(chunk)
            written += rows
    if os.path.exists(part):
        os.remove(part)
    print(f"{written:,} rows in {len(runs)} runs, the largest {max((run[3] for run in runs), default=0):,}", file=log)
    print(f"wrote {args.output} in {time.time() - started:.0f}s", file=log)


if __name__ == "__main__":
    main()
