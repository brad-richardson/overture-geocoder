#!/usr/bin/env python3
"""Build "feature in a named place" strata: streets, buildings, and places by containment.

The Explore-style query: no map position, the place is named in the text
("main st stoneham ma"). Rows come from the stamped prototype inputs
(scripts/proto_stamp_all.sh), so the town in each query is the division that
actually contains the feature. Scored by name and distance, like the gold
cases. Deterministic: ordered by md5 of the id, at most 10 per country (more
for the US/CA/AU state strata, which have only three countries to draw on).

  street_city_state   300  "<street> <town> <state code>", US/CA/AU
  street_city         300  "<street> <town>", elsewhere
  street_abbrev       150  as street_city_state with the street type
                           abbreviated or spelled out, whichever it was not
  building_city       200  "<building> <town>"            (if --buildings)
  place_city_state    300  "<place> <containing town> <state code>" where the
                           place's own address city is absent or differs
                           from that town                 (if --places)

Usage:
  python benchmarks/probes/2026-12-21-build-feature-in-place-eval.py \
      --streets streets.stamped.tsv [--buildings ...] [--places ...] \
      --divisions divisions.tsv --output benchmarks/feature-in-place-cases-v1.json
"""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

import duckdb

COLUMNS = ", ".join(f"'c{index}': 'VARCHAR'" for index in range(14))
SWAPS = [("Street", "St"), ("Avenue", "Ave"), ("Road", "Rd"), ("Drive", "Dr"),
         ("Boulevard", "Blvd"), ("Lane", "Ln"), ("Court", "Ct")]


def rows(path: Path) -> str:
    return (f"read_csv('{path}', delim='\t', header=false, quote='', escape='', "
            f"columns={{{COLUMNS}}}, null_padding=true, auto_detect=false)")


def swap_street_type(name: str) -> str | None:
    for long, short in SWAPS:
        if re.search(rf"\b{long}$", name):
            return re.sub(rf"\b{long}$", short, name)
        if re.search(rf"\b{short}$", name):
            return re.sub(rf"\b{short}$", long, name)
    return None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--streets", type=Path, required=True)
    parser.add_argument("--buildings", type=Path)
    parser.add_argument("--places", type=Path)
    parser.add_argument("--divisions", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    db = duckdb.connect()
    db.execute("SET memory_limit='6GB'; SET threads=4")
    cases = []
    used = set()

    def add(stratum, fetched, limit, per_country, query_of, tolerance):
        taken, by_country = 0, {}
        for identifier, name, kind, town, region, country, lat, lon in fetched:
            if taken >= limit:
                break
            if by_country.get(country, 0) >= per_country or (stratum, identifier) in used:
                continue
            used.add((stratum, identifier))
            query = query_of(name, town, region)
            if not query:
                continue
            by_country[country] = by_country.get(country, 0) + 1
            taken += 1
            cases.append({
                "id": f"inplace:{stratum}:{identifier}",
                "kind": "place",
                "query_style": stratum,
                "query": query,
                "expected_name": name,
                "expected_feature_type": kind,
                "expected_lat": float(lat),
                "expected_lon": float(lon),
                "tolerance_km": tolerance,
                "strata": {"country": country, "town": town, "class": kind},
            })

    select = "SELECT c0, c1, c3, c4, c5, c6, c8, c9 FROM {} WHERE {} ORDER BY md5(c0) LIMIT 60000"
    # One row in 500 is plenty to sample from, and keeps this to seconds.
    sampled = "c4 <> '' AND c1 <> c4 AND length(c1) >= 5 AND hash(c0) % 500 = 0"
    code = lambda region: region.split("-")[1]
    states = db.execute(select.format(
        rows(args.streets),
        sampled + " AND c6 IN ('US', 'CA', 'AU') AND c5 LIKE '__-%'")).fetchall()
    add("street_city_state", states, 300, 220,
        lambda name, town, region: f"{name} {town} {code(region)}", 15.0)
    add("street_abbrev", list(reversed(states)), 150, 110,
        lambda name, town, region: (
            f"{swap_street_type(name)} {town} {code(region)}"
            if swap_street_type(name) else None), 15.0)
    elsewhere = db.execute(select.format(
        rows(args.streets), sampled + " AND c6 NOT IN ('US', 'CA', 'AU')")).fetchall()
    add("street_city", elsewhere, 300, 10, lambda name, town, region: f"{name} {town}", 15.0)
    if args.buildings:
        buildings = db.execute(select.format(
            rows(args.buildings), sampled.replace("% 500", "% 50"))).fetchall()
        add("building_city", buildings, 200, 10,
            lambda name, town, region: f"{name} {town}", 5.0)
    if args.places:
        # The containing town of a place: the locality among its stamped
        # divisions that has an area of its own.
        db.execute(f"""
            CREATE TABLE town AS
            SELECT c0[1:8] AS short, any_value(c1) AS name FROM {rows(args.divisions)}
            WHERE c3 = 'locality' AND c13 <> '' GROUP BY 1 HAVING count(*) = 1
        """)
        places = db.execute(f"""
            SELECT p.c0, p.c1, p.c3, town.name, p.c5, p.c6, p.c8, p.c9
            FROM (SELECT *, unnest(string_split(c13, ' ')) AS short FROM {rows(args.places)}
                  WHERE hash(c0) % 2000 = 0 AND c6 IN ('US', 'CA', 'AU') AND c5 LIKE '__-%'
                    AND length(c1) >= 8) p
            JOIN town ON town.short = p.short
            WHERE lower(strip_accents(p.c4)) <> lower(strip_accents(town.name))
              AND position(lower(town.name) IN lower(p.c1)) = 0
            ORDER BY md5(p.c0) LIMIT 20000
        """).fetchall()
        add("place_city_state", places, 300, 150,
            lambda name, town, region: f"{name} {town} {code(region)}", 5.0)

    document = {
        "schema": "benchmark-v2-forward-cases-v1",
        "description": "Features found by a place named in the query; name-and-distance scored.",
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
