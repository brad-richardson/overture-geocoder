#!/usr/bin/env python3
"""PROTOTYPE (v10 trial): give a place the other names of a base-theme row
that has the same primary name and lies at the same spot.

A place in Overture's places theme carries one name ("Halikarnas Mozolesi");
the base theme's row for the same thing, whatever class it was given there,
often carries the name in other languages ("Mausoleum at Halicarnassus").
A place or named building takes those names as alternates when

- the primary names are the same once lowercased, and
- the base row is no wider than about 1 km, and
- the place's point lies inside the base row's box widened by 300 m, and
- a transit row (a station, a stop) names only a place that is transport.

Only names are taken; no record is added. Every join is written to
--report (place id, place name, base type/class, names taken) so that wrong
joins can be read one by one.

Usage:
  scripts/proto_join_base_names.py --rows rows.tsv --base base/*.parquet \
      --output rows.named.tsv --report joins.tsv
"""
from __future__ import annotations

import argparse
import csv
import sys
from pathlib import Path

import duckdb

REACH_DEGREES = 0.003  # about 300 m of latitude
MOST_NAMES = 12
# A base row wider than this (about 1 km) is a lake, an island or a river:
# everything named after it lies inside its box. Those get records of their
# own; only a row the size of one place gives its names away.
SMALL_DEGREES = 0.01
# A station names the shops in and around it ("Grand Central" the bank): a
# transit row gives its names only to a place that is transport itself.
TRANSPORT = "station|airport|transport|terminal|ferry|metro|rail|bus|tram"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--rows", type=Path, required=True)
    parser.add_argument("--base", nargs="+", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--memory-limit", default="6GB")
    parser.add_argument("--threads", type=int, default=6)
    args = parser.parse_args()
    db = duckdb.connect()
    db.execute(f"SET memory_limit='{args.memory_limit}'; SET threads={args.threads}")
    files = ", ".join(f"'{path}'" for path in args.base)
    db.execute(f"""
        CREATE TABLE base AS
        SELECT lower(name) AS key, type, subtype, class, xmin, xmax, ymin, ymax,
               map_keys(common) AS languages, map_values(common) AS names
        FROM read_parquet([{files}], union_by_name = true)
        WHERE len(map_keys(common)) > 0
          AND xmax - xmin <= {SMALL_DEGREES} AND ymax - ymin <= {SMALL_DEGREES}
    """)
    db.execute(f"""
        CREATE TABLE place AS
        SELECT column00 AS id, column01 AS name, column03 AS category,
               column08::DOUBLE AS lat, column09::DOUBLE AS lon, column11 AS alternates
        FROM read_csv('{args.rows}', delim = '\t', header = false, quote = '', escape = '',
                      all_varchar = true, null_padding = true, strict_mode = false)
        WHERE column12 IN ('poi', 'building')
    """)
    joins = db.execute(f"""
        SELECT place.id, any_value(place.name), any_value(place.alternates),
               list(DISTINCT base.type || '/' || coalesce(base.class, base.subtype, '')),
               flatten(list(list_zip(base.languages, base.names)))
        FROM place JOIN base ON lower(place.name) = base.key
         AND place.lon BETWEEN base.xmin - {REACH_DEGREES} AND base.xmax + {REACH_DEGREES}
         AND place.lat BETWEEN base.ymin - {REACH_DEGREES} AND base.ymax + {REACH_DEGREES}
         AND (base.subtype IS DISTINCT FROM 'transit'
              OR regexp_matches(place.category, '{TRANSPORT}'))
        GROUP BY place.id
    """).fetchall()
    extra: dict[str, str] = {}
    with args.report.open("w", newline="") as handle:
        report = csv.writer(handle, delimiter="\t")
        for place_id, name, alternates, classes, pairs in joins:
            slots = (alternates or "").split("|")
            have = {name.lower()} | {value.strip().lower() for value in slots}
            # The first other name counts like the own name when the index
            # scores a match: it is the English one or stays empty.
            first = slots[0].strip()
            english = ""
            taken: list[str] = []
            for language, value in sorted(pairs, key=lambda pair: (pair[0] != "en", pair[0], pair[1])):
                value = " ".join(value.replace("|", " ").split())
                if not value or value.lower() in have or len(taken) >= MOST_NAMES:
                    continue
                have.add(value.lower())
                if language == "en" and not first and not english:
                    english = value
                else:
                    taken.append(value)
            if english or taken:
                rest = [slot for slot in slots[1:] if slot.strip()] + taken
                extra[place_id] = "|".join([english or first] + rest).rstrip("|")
                report.writerow(
                    [place_id, name, ",".join(sorted(classes)), "|".join(([english] if english else []) + taken)]
                )
    changed = 0
    with args.rows.open(encoding="utf-8") as source, args.output.open("w", encoding="utf-8") as out:
        for line in source:
            place_id = line[: line.index("\t")]
            names = extra.get(place_id)
            if names is None:
                out.write(line)
                continue
            fields = line.rstrip("\n").split("\t")
            fields[11] = names
            out.write("\t".join(fields) + "\n")
            changed += 1
    print(f"{len(joins):,} places share a name and a spot with a base row; "
          f"{changed:,} took new names", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
