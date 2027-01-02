#!/usr/bin/env python3
"""PROTOTYPE (v10): named natural features of the base theme as rows for the
index (kind "poi", category = the base class), from proto_fetch_base.py's
files.

Admitted classes: lakes, bays, capes, straits, seas; peaks, volcanoes,
islands, peninsulas, ranges, glaciers, caves; national parks. Parks, nature
reserves and reservoirs only when they carry a Wikidata id or a name in
another language: without either they are mostly the neighbourhood green
that a street or a business of the same name should not give way to.
Never transit, never the other land uses (18 ski runs are named Mont Blanc).

One row per name and class per 0.2 degree cell (the largest box): a lake
drawn as many pieces is one answer.

Prominence, measured in docs/plans/2026-12-23-v2-base-features-plan.md
(run D): size (up to 70), a Wikidata id (30), each name in another language
(15, up to 135), and 130 more for a row with a Wikidata id that is at least
2 km across. A feature nobody wrote up starts near 0 and stays behind the
places and streets of its name; a known one leads them.

Usage:
  scripts/proto_project_base.py --base-dir base/ --output base.tsv
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

import duckdb

ADMIT = {
    "water": ("lake", "reservoir", "bay", "cape", "strait", "sea", "ocean", "lagoon"),
    "land": (
        "peak", "volcano", "island", "islet", "peninsula", "archipelago",
        "mountain_range", "glacier", "cave_entrance",
    ),
    "land_use": ("national_park", "park", "nature_reserve"),
}
NEEDS_A_WRITE_UP = ("park", "nature_reserve", "reservoir")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--base-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bbox", type=float, nargs=4, help="keep only features centered in the region")
    parser.add_argument("--memory-limit", default="6GB")
    parser.add_argument("--threads", type=int, default=6)
    args = parser.parse_args()
    db = duckdb.connect()
    db.execute(f"SET memory_limit='{args.memory_limit}'; SET threads={args.threads}")
    parts = [
        f"SELECT * FROM '{args.base_dir / (kind + '.parquet')}' WHERE class IN {classes}"
        for kind, classes in ADMIT.items()
    ]
    db.execute(f"""
        CREATE TABLE feature AS
        SELECT *, (xmin + xmax) / 2 AS lon, (ymin + ymax) / 2 AS lat,
               coalesce(len(map_keys(common)), 0) AS other_names,
               111 * sqrt(pow((xmax - xmin) * cos(radians((ymin + ymax) / 2)), 2)
                          + pow(ymax - ymin, 2)) AS diag_km
        FROM ({' UNION ALL '.join(parts)})
        WHERE length(trim(name)) > 0
          AND (class NOT IN {NEEDS_A_WRITE_UP} OR wikidata IS NOT NULL
               OR coalesce(len(map_keys(common)), 0) > 0)
    """)
    if args.bbox:
        # A feature spanning the antimeridian can have a nearly global
        # envelope. Keep its returned point inside the regional build.
        db.execute("DELETE FROM feature WHERE NOT (lon BETWEEN ? AND ? AND lat BETWEEN ? AND ?)",
                   [args.bbox[i] for i in (0, 2, 1, 3)])
    db.execute("""
        CREATE TABLE kept AS SELECT * FROM feature
        QUALIFY row_number() OVER (
            PARTITION BY lower(name), class, floor(lon / 0.2), floor(lat / 0.2)
            ORDER BY diag_km DESC, id) = 1
    """)
    admitted = db.sql("SELECT count(*) FROM feature").fetchall()[0][0]
    kept = db.sql("SELECT count(*) FROM kept").fetchall()[0][0]
    print(f"admitted rows {admitted:,}, after dedupe {kept:,}", file=sys.stderr)
    for kind, count in db.sql("SELECT class, count(*) FROM kept GROUP BY 1 ORDER BY 2 DESC").fetchall():
        print(f"  {kind}: {count:,}", file=sys.stderr)
    clean = "regexp_replace({}, '[\\t\\n\\r|]+', ' ', 'g')"
    # Other names in the order base gives them. Putting the English one first
    # (or leaving the first, free slot empty) was measured and lost typed
    # local names: docs/plans/2026-12-23-v2-base-features-plan.md.
    alternates = (
        "regexp_replace(coalesce(array_to_string(list_distinct(list_filter("
        "map_values(common), lambda v: v <> name)), '|'), ''), '[\\t\\n\\r]+', ' ', 'g')"
    )
    db.execute(f"""
        COPY (
            SELECT 'base:' || id, {clean.format('name')}, '', class, '', '', '',
                   least(255,
                         least(70, 25 * log10(1 + diag_km))
                         + CASE WHEN wikidata IS NOT NULL THEN 30 ELSE 0 END
                         + CASE WHEN wikidata IS NOT NULL AND diag_km >= 2 THEN 130 ELSE 0 END
                         + least(135, 15 * other_names))::INTEGER,
                   round(lat, 7), round(lon, 7), 0, {alternates}, 'poi'
            FROM kept
        ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
    """)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
