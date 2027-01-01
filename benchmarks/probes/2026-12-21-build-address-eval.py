#!/usr/bin/env python3
"""Build street-address strata: "<number> <street> <city> [<state>] [<postcode>]".

Sampled from the Overture addresses theme itself, so this measures whether an
address that is in the data can be found by typing it, not address coverage.
No map position. Scored by name ("<number> <street>") and distance (200 m), so
a namesake street elsewhere in the same city counts as a miss. Deterministic:
ordered by md5 of the id.

  addr_city_state  300  "<number> <street> <city> <state code>", US/CA/AU
  addr_postcode    150  the same with the postcode appended, US
  addr_abbrev      150  as addr_city_state with the street type abbreviated
                        or spelled out, whichever it was not
  addr_city        300  "<street> <number> <city>" (number first in FR and
                        the English-speaking countries), at most 12 a country

Only addresses with a plain number (digits and at most one letter), no unit
and a city are sampled.

Usage:
  python benchmarks/probes/2026-12-21-build-address-eval.py \
      --source '<release>/theme=addresses/type=address/*.parquet' \
      --output benchmarks/address-eval-cases-v1.json
"""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

import duckdb

NUMBER_FIRST = {"US", "CA", "AU", "NZ", "GB", "IE", "FR", "LU"}
SWAPS = [("Street", "St"), ("Avenue", "Ave"), ("Road", "Rd"), ("Drive", "Dr"),
         ("Boulevard", "Blvd"), ("Lane", "Ln"), ("Court", "Ct")]


def swap_street_type(name: str) -> str | None:
    for long, short in SWAPS:
        for a, b in ((long, short), (short, long)):
            if re.search(rf"\b{a}$", name, flags=re.IGNORECASE):
                replacement = b.upper() if name.isupper() else b
                return re.sub(rf"\b{a}$", replacement, name, flags=re.IGNORECASE)
    return None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    db = duckdb.connect()
    db.execute("INSTALL spatial; LOAD spatial; SET memory_limit='8GB'; SET threads=8")
    fetched = db.execute(f"""
        SELECT id, country,
               CASE WHEN len(address_levels) >= 2 THEN address_levels[1].value END AS region,
               address_levels[len(address_levels)].value AS city,
               postcode, trim(street) AS street, trim(number) AS number,
               st_y(geometry) AS lat, st_x(geometry) AS lon
        FROM read_parquet('{args.source}')
        WHERE hash(id) % 5000 = 0 AND unit IS NULL AND street IS NOT NULL
          AND regexp_full_match(trim(number), '[0-9]+[A-Za-z]?')
          AND address_levels[len(address_levels)].value IS NOT NULL
          AND length(trim(street)) >= 5
        ORDER BY md5(id)
    """).fetchall()
    cases = []
    used = set()

    def add(stratum, rows, limit, per_country, query_of):
        taken, by_country = 0, {}
        for identifier, country, region, city, postcode, street, number, lat, lon in rows:
            if taken >= limit:
                break
            if by_country.get(country, 0) >= per_country or (stratum, identifier) in used:
                continue
            made = query_of(country, region, city, postcode, street, number)
            if not made:
                continue
            query, name = made
            used.add((stratum, identifier))
            by_country[country] = by_country.get(country, 0) + 1
            taken += 1
            cases.append({
                "id": f"address:{stratum}:{identifier}",
                "kind": "place",
                "query_style": stratum,
                "query": query,
                "expected_name": name,
                "expected_feature_type": "address",
                "expected_lat": float(lat),
                "expected_lon": float(lon),
                "tolerance_km": 0.2,
                "strata": {"country": country, "town": city},
            })

    def named(country, street, number):
        number = number.upper()
        return f"{number} {street}" if country in NUMBER_FIRST else f"{street} {number}"

    states = [row for row in fetched
              if row[1] in ("US", "CA", "AU") and row[2] and re.fullmatch(r"[A-Za-z]{2,3}", row[2])]
    add("addr_city_state", states, 300, 220,
        lambda country, region, city, postcode, street, number: (
            f"{number} {street} {city} {region}", named(country, street, number)))
    add("addr_postcode", [row for row in reversed(states) if row[1] == "US" and row[4]], 150, 150,
        lambda country, region, city, postcode, street, number: (
            f"{number} {street} {city} {region} {postcode}", named(country, street, number)))
    add("addr_abbrev", states[len(states) // 3:], 150, 110,
        lambda country, region, city, postcode, street, number: (
            (f"{number} {swap_street_type(street)} {city} {region}",
             named(country, street, number)) if swap_street_type(street) else None))
    add("addr_city", [row for row in fetched if row[1] not in ("US", "CA", "AU")], 300, 12,
        lambda country, region, city, postcode, street, number: (
            f"{named(country, street, number)} {city}", named(country, street, number)))

    document = {
        "schema": "benchmark-v2-forward-cases-v1",
        "description": "Street addresses typed with their city; name-and-distance scored.",
        "cases": cases,
    }
    args.output.write_text(json.dumps(document, ensure_ascii=False, indent=1) + "\n")
    counts = {}
    for case in cases:
        counts[case["query_style"]] = counts.get(case["query_style"], 0) + 1
    print(json.dumps(counts))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
