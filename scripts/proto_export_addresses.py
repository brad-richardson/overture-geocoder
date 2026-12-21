#!/usr/bin/env python3
"""PROTOTYPE: export Overture addresses, sorted so one street's house numbers
are adjacent, for `proto-numbers` to fold into street records and a
house-number table.

Output TSV columns: country, region, city, postcode, street, number, unit,
lon, lat, id. Sorted by (country, region, city-or-postcode, street), each
compared case-insensitively. Rows without a street or a number are left out:
a street with no numbers is already covered by the road streets.
"""

import argparse
import time

import duckdb


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True, help="glob of address parquet files")
    parser.add_argument("--output", required=True)
    parser.add_argument("--temp", required=True)
    parser.add_argument("--memory", default="24GB")
    parser.add_argument("--threads", type=int, default=12)
    args = parser.parse_args()

    started = time.time()
    con = duckdb.connect()
    con.execute("INSTALL spatial; LOAD spatial")
    con.execute(f"SET memory_limit = '{args.memory}'")
    con.execute(f"SET threads = {args.threads}")
    con.execute(f"SET temp_directory = '{args.temp}'")
    con.execute("SET preserve_insertion_order = false")
    clean = "regexp_replace(trim({}), '[\\t\\n\\r]+', ' ', 'g')"
    con.execute(
        f"""
        COPY (
            SELECT country,
                   CASE WHEN len(address_levels) >= 2
                        THEN coalesce({clean.format("address_levels[1].value")}, '')
                        ELSE '' END AS region,
                   coalesce({clean.format("address_levels[len(address_levels)].value")},
                            {clean.format("postal_city")}, '') AS city,
                   coalesce({clean.format("postcode")}, '') AS postcode,
                   {clean.format("street")} AS street,
                   {clean.format("number")} AS number,
                   coalesce({clean.format("unit")}, '') AS unit,
                   round(st_x(geometry), 7) AS lon,
                   round(st_y(geometry), 7) AS lat,
                   id
            FROM read_parquet('{args.source}')
            WHERE street IS NOT NULL AND number IS NOT NULL
              AND trim(street) <> '' AND trim(number) <> ''
            ORDER BY country, lower(region),
                     CASE WHEN city <> '' THEN lower(city) ELSE postcode END,
                     lower(street)
        ) TO '{args.output}' (FORMAT csv, DELIMITER '\t', HEADER false, QUOTE '')
        """
    )
    print(f"wrote {args.output} in {time.time() - started:.0f}s")


if __name__ == "__main__":
    main()
