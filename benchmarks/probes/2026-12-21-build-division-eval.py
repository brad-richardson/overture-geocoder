#!/usr/bin/env python3
"""Build the divisions strata of the forward evaluation set.

Companion to 2026-12-21-build-forward-eval-v2.py, which samples places only.
Cases are scored by name and distance (no GERS id), as the curated gold cases
are, so a locality and the county of the same name around it both count and
the set stays usable across Overture releases.

Strata (deterministic: ordered by md5 of the id):
  div_name          150  a large city's primary name alone; it must be the
                         most populous division carrying that name
  div_name_region   200  "<name> <region name>" or "<name> <region code>"
  div_name_country  150  "<name> <country, in English>"
  div_exonym        150  the English name where it differs from the primary
  div_region        100  a region or country by name
  div_typeahead     150  the first 60% of a large city's name, autocomplete on,
                         no location; must appear in the top 5

Usage:
  python benchmarks/probes/2026-12-21-build-division-eval.py \
      --release 2026-12-16.0 --output benchmarks/division-eval-cases-v1.json
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import duckdb


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--release", required=True)
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    source = f"{args.local_root}/{args.release}/theme=divisions/type=division/*.parquet"
    db = duckdb.connect()
    db.execute(f"""
        CREATE TABLE d AS
        SELECT id, names."primary" AS name, names.common['en'] AS en, subtype, country, region,
               coalesce(population, 0) AS population, bbox.ymin AS lat, bbox.xmin AS lon,
               hierarchies[1] AS ancestors, md5(id) AS h
        FROM read_parquet('{source}')
        WHERE names."primary" IS NOT NULL AND bbox.xmin IS NOT NULL
    """)
    db.execute("""
        CREATE TABLE city AS
        SELECT d.*,
               (SELECT coalesce(p.en, p.name) FROM d p
                 WHERE p.id = list_filter(d.ancestors, a -> a.subtype = 'region')[1].division_id)
                 AS region_name,
               (SELECT coalesce(p.en, p.name) FROM d p
                 WHERE p.id = list_filter(d.ancestors, a -> a.subtype = 'country')[1].division_id)
                 AS country_name,
               max(population) OVER (PARTITION BY lower(name)) AS top_for_name,
               row_number() OVER (PARTITION BY country, subtype = 'locality' ORDER BY h) AS nth
        FROM d
        WHERE subtype = 'locality'
    """)
    cases = []

    def add(stratum, rows, limit, query_of, extra=None, per_country=12):
        # Capped per country in Python: QUALIFY row_number() with ORDER BY ...
        # LIMIT trips a DuckDB 1.5 optimizer assertion.
        taken, by_country = 0, {}
        for row in rows:
            if taken >= limit:
                break
            if by_country.get(row[3], 0) >= per_country:
                continue
            by_country[row[3]] = by_country.get(row[3], 0) + 1
            taken += 1
            record = dict(zip(("id", "name", "en", "country", "region", "population", "lat",
                               "lon", "region_name", "country_name"), row))
            query = query_of(record)
            if not query:
                continue
            case = {
                "id": f"div:{stratum}:{record['id']}",
                "kind": "place",
                "query_style": stratum,
                "query": query,
                "expected_name": record["name"],
                "expected_feature_type": "locality",
                "expected_lat": record["lat"],
                "expected_lon": record["lon"],
                "tolerance_km": 50.0,
                "strata": {"country": record["country"], "population": record["population"]},
            }
            case.update(extra or {})
            cases.append(case)

    columns = "id, name, en, country, region, population, lat, lon, region_name, country_name"
    # At most 12 per country per stratum so no one country dominates.
    add("div_name", db.execute(f"""
        SELECT {columns} FROM city
        WHERE population >= 300000 AND population = top_for_name AND nth <= 4000
        ORDER BY h""").fetchall(), 150, lambda r: r["name"])
    add("div_name_region", db.execute(f"""
        SELECT {columns} FROM city
        WHERE population >= 20000 AND region_name IS NOT NULL AND region_name <> name
        ORDER BY h""").fetchall(), 200,
        lambda r: f"{r['name']} " + (
            r["region"].split("-")[1]
            if r["country"] in ("US", "CA", "AU") and int(r["id"][0], 16) % 2 == 0
            else r["region_name"]))
    add("div_name_country", db.execute(f"""
        SELECT {columns} FROM city
        WHERE population >= 50000 AND country_name IS NOT NULL AND country_name <> name
        ORDER BY h DESC""").fetchall(), 150,
        lambda r: f"{r['name']} {r['country_name']}")
    add("div_exonym", db.execute(f"""
        SELECT {columns} FROM city
        WHERE population >= 100000 AND en IS NOT NULL
          AND strip_accents(lower(en)) <> strip_accents(lower(name))
        ORDER BY h""").fetchall(), 150, lambda r: r["en"])
    add("div_typeahead", db.execute(f"""
        SELECT {columns} FROM city
        WHERE population >= 500000 AND population = top_for_name AND length(name) >= 5
        ORDER BY h DESC""").fetchall(), 150,
        lambda r: r["name"][: max(4, round(len(r["name"]) * 0.6))],
        {"request_params": {"autocomplete": "true"}, "expect_within_rank": 5})
    regions = db.execute("""
        SELECT id, name, en, country, region, population, lat, lon, NULL, NULL FROM d
        WHERE subtype IN ('region', 'country')
          AND (subtype = 'country' OR population >= 1000000)
        ORDER BY h""").fetchall()
    before = len(cases)
    add("div_region", regions, 100, lambda r: r["en"] or r["name"], per_country=3)
    for case in cases[before:]:
        # A region's label point is arbitrary within it.
        case["tolerance_km"] = 400.0
        case["expected_feature_type"] = "region"

    document = {
        "schema": "benchmark-v2-forward-cases-v1",
        "description": "Division strata for the forward evaluation set; name-and-distance scored.",
        "overture_release": args.release,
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
