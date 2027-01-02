#!/usr/bin/env python3
"""Project Overture divisions to the TSV the search-index prototype builds from.

PROTOTYPE input stage for crates/geocoder-proto, the divisions counterpart of
proto_project_places.py. One row per named division, 14 fields:

  id, name, '', subtype, context, region, country, prominence, lat, lon, 0,
  alt_names, 'division', extent

`context` is what a person may type after the name to say which one they mean:
the names (local and English) of every ancestor, the region code's suffix
("IL" of US-IL) and the country code. `alt_names` is every other name the
division carries (all languages plus alternates), '|'-separated, the
English one first (that slot is empty when there is none).

`extent` is the bounding box of the division's land area
(xmin,ymin,xmax,ymax), empty for divisions that are only a point.

`prominence` puts divisions on the same 0-255 scale as places: countries 255,
regions 240, otherwise 100 + 25 x log10(population), falling back to Overture's
cartographic prominence and then to the subtype.

Usage:
  python scripts/proto_project_divisions.py --release 2026-12-16.0 \
      --output /mnt/share/overture-local/proto/divisions-2026-12-16.0.tsv
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import duckdb

COUNTRY_ALIASES = {"US": "USA America", "GB": "UK Britain", "AE": "UAE"}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", required=True)
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bbox", type=float, nargs=4,
                        help="regional build with division areas already clipped to this box")
    parser.add_argument("--memory-limit", default="8GB")
    parser.add_argument("--threads", type=int, default=8)
    args = parser.parse_args()

    source = f"{args.local_root}/{args.release}/theme=divisions/type=division/*.parquet"
    connection = duckdb.connect()
    connection.execute(f"SET memory_limit='{args.memory_limit}'")
    connection.execute(f"SET threads={args.threads}")
    connection.execute("CREATE TEMP TABLE alias(country VARCHAR, words VARCHAR)")
    connection.executemany("INSERT INTO alias VALUES (?, ?)", list(COUNTRY_ALIASES.items()))
    started = time.time()
    clean = "regexp_replace(coalesce({}, ''), '[\\t\\n\\r]+', ' ', 'g')"
    name = clean.format('d.names."primary"')
    context = clean.format("""concat_ws(' ', context.words,
                        CASE WHEN regexp_matches(split_part(d.region, '-', 2), '^[A-Z]{2,3}$')
                             THEN split_part(d.region, '-', 2) END,
                        d.country, alias.words)""")
    # The English name always comes first (an empty first slot if there is none
    # or it is the primary), because it is the one alternate ranked on a par
    # with the primary name.
    alt_names = clean.format("""array_to_string(list_concat(
                        [CASE WHEN d.names.common['en'] <> d.names."primary"
                              THEN replace(d.names.common['en'], '|', ' ') ELSE '' END],
                        list_slice(list_filter(list_distinct(
                        list_transform(
                            list_concat(map_values(coalesce(d.names.common, MAP {})),
                                        list_transform(coalesce(d.names.rules, []), lambda r: r."value")),
                            lambda v: replace(v, '|', ' '))),
                        lambda v: v IS NOT NULL AND v <> d.names."primary"
                             AND v IS DISTINCT FROM d.names.common['en']), 1, 80),
                        -- A region answers to its full code ("US-CA") and a
                        -- country to its code and aliases ("US", "USA"). The
                        -- bare suffix ("CA") is not a name: it is the code of
                        -- a region in dozens of countries, and is matched on
                        -- the index entry instead.
                        CASE WHEN d.subtype = 'region' AND d.region IS NOT NULL
                             THEN [d.region]
                             WHEN d.subtype IN ('country', 'dependency')
                             THEN list_concat([d.country],
                                              string_split(coalesce(alias.words, ''), ' '))
                             ELSE [] END), '|')""")
    areas = str(source).replace("type=division/", "type=division_area/")
    regional = ""
    if args.bbox:
        # Include point-only divisions, overlapping outlines and ancestors
        # even if their centers are outside the region. Restrict the expensive
        # name and context joins before materializing the nested columns.
        west, south, east, north = args.bbox
        connection.execute("""
            CREATE TEMP TABLE wanted AS
            WITH local AS (
                SELECT id, hierarchies[1] AS ancestors FROM read_parquet(?)
                WHERE (bbox.xmin BETWEEN ? AND ? AND bbox.ymin BETWEEN ? AND ?)
                   OR id IN (SELECT division_id FROM read_parquet(?))
            )
            SELECT id FROM local
            UNION SELECT unnest(ancestors).division_id AS id FROM local
        """, [source, west, east, south, north, areas])
        regional = "SEMI JOIN wanted USING (id)"
    connection.execute(f"""
        CREATE TEMP TABLE d AS
        SELECT id, names, subtype, class, country, region, population,
               hierarchies[1] AS ancestors, bbox, cartography.prominence AS carto
        FROM read_parquet('{source}') {regional}
        WHERE names."primary" IS NOT NULL AND length(trim(names."primary")) > 0
          AND bbox.xmin IS NOT NULL
    """)
    connection.execute("""
        CREATE TEMP TABLE context AS
        SELECT d.id,
               -- In a fixed order (docs/plans/2026-12-24-v2-tie-rules.md): the
               -- words are a set, and their order must not depend on the run.
               string_agg(DISTINCT concat_ws(' ', a."name", parent.names."primary",
                                             parent.names.common['en']), ' '
                          ORDER BY concat_ws(' ', a."name", parent.names."primary",
                                             parent.names.common['en'])) AS words
        FROM d, unnest(d.ancestors) AS t(a)
        LEFT JOIN d AS parent ON parent.id = a.division_id
        WHERE a.division_id <> d.id
        GROUP BY d.id
    """)
    # The bounding box of the division's land area, where it has one: the
    # query side reads a posting list inside it when the division is named.
    connection.execute(f"""
        CREATE TEMP TABLE extent AS
        SELECT division_id,
               concat_ws(',', round(min(bbox.xmin), 5), round(min(bbox.ymin), 5),
                              round(max(bbox.xmax), 5), round(max(bbox.ymax), 5)) AS box
        FROM read_parquet('{areas}')
        WHERE is_land
        GROUP BY division_id
    """)
    connection.execute(f"""
        COPY (
            SELECT d.id,
                   {name},
                   '',
                   d.subtype,
                   {context},
                   coalesce(d.region, ''),
                   coalesce(d.country, ''),
                   CASE
                     WHEN d.subtype IN ('country', 'dependency') THEN 255
                     WHEN d.subtype = 'region' THEN 240
                     ELSE greatest(0, (CASE
                       WHEN d.population > 0
                         THEN least(254, 100 + 25 * log10(d.population))
                       WHEN d.carto IS NOT NULL THEN 100 + least(d.carto, 100)
                       WHEN d.subtype = 'county' THEN 160
                       WHEN d.subtype = 'locality' THEN
                         CASE d.class WHEN 'megacity' THEN 250 WHEN 'city' THEN 215
                                      WHEN 'town' THEN 190 WHEN 'village' THEN 165
                                      WHEN 'hamlet' THEN 140 ELSE 130 END
                       WHEN d.subtype = 'localadmin' THEN 120
                       WHEN d.subtype = 'macrohood' THEN 100
                       WHEN d.subtype = 'neighborhood' THEN 90
                       ELSE 80 END)
                       - CASE WHEN d.subtype IN ('county', 'localadmin') THEN 5 ELSE 0 END)
                   END::INTEGER,
                   round(d.bbox.ymin, 7),
                   round(d.bbox.xmin, 7),
                   0,
                   {alt_names},
                   'division',
                   coalesce(extent.box, '')
            FROM d
            LEFT JOIN extent ON extent.division_id = d.id
            LEFT JOIN context ON context.id = d.id
            LEFT JOIN alias ON alias.country = d.country
        ) TO '{args.output}' (FORMAT CSV, DELIMITER '\t', HEADER false, QUOTE '', ESCAPE '')
    """)
    print(f"wrote {args.output} in {time.time() - started:.0f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
