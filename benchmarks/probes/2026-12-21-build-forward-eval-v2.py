#!/usr/bin/env python3
"""Build the broad forward-search evaluation set (forward-eval-cases-v2).

Why: the frozen sets (55 gold, 200 everyday, 40 proximity, 22 variant, 114
natural-feature) are too small and too narrow to steer retrieval work. The
everyday set is ~70% registry names no map carries, nothing measures typos or
typeahead, and long names (28% of the corpus) have no stratum. This builder
draws ~2,000 cases from the local Overture Places mirror so that every lever
on the search-quality list has a stratum that can register it.

What this set is, and is not. Every case is sampled from the corpus the index
is built from and carries the record's GERS id. A hit therefore means "the
index can retrieve and rank a record it holds for a query a user could
plausibly type" -- a retrievability and ranking measure. It says nothing about
whether Overture has the right places; the independently sourced sets (gold,
natural-feature, quarantined everyday) keep that job and stay frozen.

Strata (query_style), each stratified across countries and category families:

  name_locality   "<name> <locality>" for a record that states its locality
  unique_name     bare name that is unique planet-wide, 1-3 words
  long_name       bare name of 4+ words, unique planet-wide
  proximity       bare name with a point 0.3-1.5 km away; the name is shared
                  by other records, and any instance within 2 km of the
                  point is a hit
  typo            name_locality with one edit (swap, drop, or replace) in one
                  word of 5+ letters; control_query is the clean spelling
  variant         apostrophe dropped / "&" <-> "and" / diacritics stripped,
                  with a nearby point; control_query is the corpus spelling
  typeahead       a prefix of the name with a nearby point and
                  autocomplete=true; the record is expected in the top 5

Sampling is deterministic: rows are chosen by md5(id), and every derived value
(displacement bearing, edit position) comes from md5 of the case id. The same
mirror yields the same file.

Source (no credentials, no network):
  $OVERTURE_LOCAL/<release>/theme=places/type=place/*.parquet

Usage:
  python benchmarks/probes/2026-12-21-build-forward-eval-v2.py \
      [--release 2026-12-16.0] [--local-root /mnt/share/overture-local]
"""

import argparse
import hashlib
import json
import re
import unicodedata
from collections import Counter, defaultdict
from datetime import datetime, timezone
from math import asin, atan2, cos, degrees, radians, sin
from pathlib import Path

import duckdb

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / "benchmarks/forward-eval-cases-v2.json"
CASES_SCHEMA = "benchmark-v2-forward-cases-v1"

# One row in SAMPLE_MODULUS is drawn into the working sample (~500k of ~99M).
SAMPLE_MODULUS = 200
TARGETS = {
    "name_locality": 400,
    "unique_name": 300,
    "long_name": 200,
    "proximity": 300,
    "typo": 300,
    "variant": 200,
    "typeahead": 300,
}
# No country may supply more than this share of one stratum, so the set does
# not collapse onto the United States (about a fifth of the corpus).
COUNTRY_SHARE_CAP = 0.08
TYPEAHEAD_TOP_K = 5
EARTH_RADIUS_KM = 6371.0088

LATIN_WORD = re.compile(r"^[a-z]+$")
KEYBOARD_NEIGHBORS = {
    "a": "s", "b": "v", "c": "x", "d": "s", "e": "r", "f": "d", "g": "f",
    "h": "g", "i": "o", "j": "h", "k": "j", "l": "k", "m": "n", "n": "m",
    "o": "i", "p": "o", "q": "w", "r": "e", "s": "a", "t": "r", "u": "y",
    "v": "c", "w": "q", "x": "z", "y": "t", "z": "x",
}


def stable_int(*parts):
    digest = hashlib.md5("|".join(str(part) for part in parts).encode()).hexdigest()
    return int(digest[:12], 16)


def displace(lat, lon, bearing_deg, distance_km):
    lat1, lon1, bearing = radians(lat), radians(lon), radians(bearing_deg)
    angular = distance_km / EARTH_RADIUS_KM
    lat2 = asin(sin(lat1) * cos(angular) + cos(lat1) * sin(angular) * cos(bearing))
    lon2 = lon1 + atan2(
        sin(bearing) * sin(angular) * cos(lat1), cos(angular) - sin(lat1) * sin(lat2)
    )
    return round(degrees(lat2), 6), round((degrees(lon2) + 540) % 360 - 180, 6)


def nearby_point(row, case_id):
    """A point 0.3-1.5 km from the record, on a deterministic bearing."""
    seed = stable_int(case_id, "displace")
    distance = 0.3 + (seed % 1200) / 1000.0
    lat, lon = displace(row["lat"], row["lon"], seed % 360, distance)
    return [lon, lat], round(distance, 3)


def words(name):
    return name.split()


def strip_diacritics(text):
    decomposed = unicodedata.normalize("NFKD", text)
    return "".join(char for char in decomposed if not unicodedata.combining(char))


def is_latin(name):
    letters = [char for char in name if char.isalpha()]
    return bool(letters) and all("LATIN" in unicodedata.name(char, "") for char in letters)


def script_of(name):
    for char in name:
        if char.isalpha():
            label = unicodedata.name(char, "")
            for script in ("LATIN", "CYRILLIC", "ARABIC", "CJK", "HIRAGANA", "KATAKANA",
                           "HANGUL", "THAI", "DEVANAGARI", "GREEK", "HEBREW"):
                if script in label:
                    return script.lower()
            return "other"
    return "none"


def family_of(category):
    return (category or "uncategorized").split("_")[0]


def typo_of(query_name, case_id):
    """One edit in one Latin word of 5+ letters. None when no word qualifies."""
    parts = words(query_name)
    eligible = [
        index for index, word in enumerate(parts)
        if len(word) >= 5 and LATIN_WORD.match(word.lower())
    ]
    if not eligible:
        return None, None
    seed = stable_int(case_id, "typo")
    index = eligible[seed % len(eligible)]
    word = parts[index]
    # Never touch the first letter: users rarely get it wrong, and it would
    # also defeat any prefix-based recovery for the wrong reason.
    position = 1 + (seed // 7) % (len(word) - 2)
    kind = ("transpose", "delete", "substitute")[(seed // 97) % 3]
    if kind == "transpose" and word[position] != word[position + 1]:
        edited = word[:position] + word[position + 1] + word[position] + word[position + 2:]
    elif kind == "substitute" and word[position].lower() in KEYBOARD_NEIGHBORS:
        edited = word[:position] + KEYBOARD_NEIGHBORS[word[position].lower()] + word[position + 1:]
    else:
        kind = "delete"
        edited = word[:position] + word[position + 1:]
    if edited.lower() == word.lower():
        return None, None
    parts[index] = edited
    return " ".join(parts), kind


def variant_of(name):
    """The spelling a user types for a name the corpus stores differently."""
    if "'" in name or "\u2019" in name:
        return name.replace("'", "").replace("\u2019", ""), "apostrophe"
    if " & " in name:
        return name.replace(" & ", " and "), "ampersand"
    folded = strip_diacritics(name)
    if folded != name and is_latin(name):
        return folded, "diacritic"
    return None, None


def prefix_of(name, case_id):
    """A typeahead prefix: 3-8 characters, or the first word plus 2 characters."""
    seed = stable_int(case_id, "prefix")
    parts = words(name)
    if len(parts) >= 2 and seed % 2 == 0 and len(parts[1]) >= 3:
        prefix, shape = f"{parts[0]} {parts[1][:2]}", "word_plus_2"
    else:
        length = (3, 4, 5, 6, 8)[seed % 5]
        prefix, shape = name[:length], f"chars_{length}"
    if len(prefix) >= len(name) or len(prefix.strip()) < 3:
        return None, None
    return prefix.rstrip(), shape


def load_sample(connection, places):
    connection.execute(f"""
        CREATE TEMP TABLE sample AS
        SELECT id,
               names."primary" AS name,
               bbox.ymin AS lat,
               bbox.xmin AS lon,
               addresses[1].country AS country,
               addresses[1].locality AS locality,
               coalesce(basic_category, taxonomy."primary") AS category,
               brand.names."primary" AS brand,
               confidence
        FROM read_parquet('{places}')
        WHERE ('0x' || md5(id)[:8])::BIGINT % {SAMPLE_MODULUS} = 0
          AND names."primary" IS NOT NULL
          AND length(trim(names."primary")) BETWEEN 3 AND 80
          AND addresses[1].country IS NOT NULL
          AND coalesce(operating_status, 'open') = 'open'
          AND bbox.xmin IS NOT NULL
    """)
    # Planet-wide frequency of each sampled name, so "unique" means unique in
    # the whole corpus and not merely within the sample.
    connection.execute(f"""
        CREATE TEMP TABLE name_counts AS
        SELECT lower(names."primary") AS key, count(*) AS planet_count
        FROM read_parquet('{places}')
        WHERE lower(names."primary") IN (SELECT DISTINCT lower(name) FROM sample)
        GROUP BY 1
    """)
    rows = connection.execute("""
        SELECT s.*, c.planet_count
        FROM sample s JOIN name_counts c ON c.key = lower(s.name)
        ORDER BY md5(s.id)
    """).to_arrow_table().to_pylist()
    for row in rows:
        row["name"] = " ".join(row["name"].split())
    return rows


def pick(rows, style, target, predicate, used):
    """Take `target` rows in md5 order, capped per country and per family."""
    country_cap = max(2, int(target * COUNTRY_SHARE_CAP))
    family_cap = max(4, int(target * 0.25))
    by_country, by_family, chosen = Counter(), Counter(), []
    for row in rows:
        if len(chosen) >= target:
            break
        if row["id"] in used or not predicate(row):
            continue
        family = family_of(row["category"])
        if by_country[row["country"]] >= country_cap or by_family[family] >= family_cap:
            continue
        by_country[row["country"]] += 1
        by_family[family] += 1
        used.add(row["id"])
        chosen.append(row)
    if len(chosen) < target:
        raise SystemExit(f"{style}: only {len(chosen)} of {target} rows available")
    return chosen


def base_case(row, style, query, **extra):
    case = {
        "id": f"eval2:{style}:{row['id']}",
        "kind": "place",
        "query_style": style,
        "query": query,
        "expected_name": row["name"],
        "alt_names": [],
        "expected_gers_id": row["id"],
        "expected_lat": row["lat"],
        "expected_lon": row["lon"],
        "tolerance_km": 1.0,
        "strata": {
            "scope": style,
            "country": row["country"],
            "category_family": family_of(row["category"]),
            "script": script_of(row["name"]),
            "name_words": len(words(row["name"])),
            "planet_name_count": row["planet_count"],
            "has_brand": bool(row["brand"]),
        },
    }
    case.update(extra)
    return case


def build_cases(rows):
    used, cases = set(), []

    def has_locality(row):
        locality = row["locality"]
        return bool(locality) and locality.lower() not in row["name"].lower()

    for row in pick(rows, "name_locality", TARGETS["name_locality"],
                    lambda r: has_locality(r) and len(words(r["name"])) <= 4, used):
        cases.append(base_case(row, "name_locality", f"{row['name']} {row['locality']}"))

    for row in pick(rows, "unique_name", TARGETS["unique_name"],
                    lambda r: r["planet_count"] == 1 and len(words(r["name"])) <= 3
                    and len(r["name"]) >= 6, used):
        cases.append(base_case(row, "unique_name", row["name"]))

    for row in pick(rows, "long_name", TARGETS["long_name"],
                    lambda r: r["planet_count"] == 1 and 4 <= len(words(r["name"])) <= 8,
                    used):
        cases.append(base_case(row, "long_name", row["name"]))

    # Half shared names (chains and common names), half rarer ones, so the
    # stratum covers both "which Starbucks" and "the cafe round the corner".
    half = TARGETS["proximity"] // 2
    for predicate in (lambda r: r["planet_count"] >= 50, lambda r: 2 <= r["planet_count"] < 50):
        for row in pick(rows, "proximity", half,
                        lambda r, p=predicate: p(r) and len(words(r["name"])) <= 4, used):
            case = base_case(row, "proximity", row["name"])
            case["proximity"], offset = nearby_point(row, case["id"])
            case["strata"]["offset_km"] = offset
            # A shared name has other instances nearby, and any of them is a
            # correct answer. The runner's chain-proximity scorer accepts a
            # name match within this distance of the stated point; the GERS
            # id is construction provenance only.
            case["proximity_assert"] = {"nearest_within_km": 2.0, "offset_km": offset}
            cases.append(case)

    def typo_ready(row):
        return has_locality(row) and is_latin(row["name"]) and \
            typo_of(row["name"], f"eval2:typo:{row['id']}")[0] is not None

    for row in pick(rows, "typo", TARGETS["typo"], typo_ready, used):
        case_id = f"eval2:typo:{row['id']}"
        edited, kind = typo_of(row["name"], case_id)
        case = base_case(row, "typo", f"{edited} {row['locality']}",
                         control_query=f"{row['name']} {row['locality']}")
        case["strata"]["edit"] = kind
        cases.append(case)

    # Fixed shares per class, so one common class cannot crowd out the others.
    variant_shares = {"apostrophe": 0.35, "ampersand": 0.30, "diacritic": 0.35}
    for kind, share in variant_shares.items():
        for row in pick(rows, f"variant/{kind}", round(TARGETS["variant"] * share),
                        lambda r, k=kind: variant_of(r["name"])[1] == k, used):
            spelling, _ = variant_of(row["name"])
            case = base_case(row, "variant", spelling, control_query=row["name"])
            case["proximity"], case["strata"]["offset_km"] = nearby_point(row, case["id"])
            case["strata"]["variant_class"] = kind
            cases.append(case)

    def typeahead_ready(row):
        return len(row["name"]) >= 6 and \
            prefix_of(row["name"], f"eval2:typeahead:{row['id']}")[0] is not None

    for row in pick(rows, "typeahead", TARGETS["typeahead"], typeahead_ready, used):
        case_id = f"eval2:typeahead:{row['id']}"
        prefix, shape = prefix_of(row["name"], case_id)
        case = base_case(row, "typeahead", prefix, control_query=row["name"],
                         request_params={"autocomplete": "true"},
                         expect_within_rank=TYPEAHEAD_TOP_K)
        case["proximity"], case["strata"]["offset_km"] = nearby_point(row, case["id"])
        case["strata"]["prefix_shape"] = shape
        cases.append(case)

    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", default="2026-12-16.0")
    parser.add_argument("--local-root", type=Path, default=Path("/mnt/share/overture-local"))
    parser.add_argument("--output", type=Path, default=OUT)
    parser.add_argument("--memory-limit", default="8GB")
    args = parser.parse_args()

    places = f"{args.local_root}/{args.release}/theme=places/type=place/*.parquet"
    connection = duckdb.connect()
    connection.execute(f"SET memory_limit='{args.memory_limit}'")
    connection.execute("SET threads=6")
    rows = load_sample(connection, places)
    cases = build_cases(rows)

    by_style = Counter(case["query_style"] for case in cases)
    countries = defaultdict(Counter)
    for case in cases:
        countries[case["query_style"]][case["strata"]["country"]] += 1
    document = {
        "schema": CASES_SCHEMA,
        "meta": {
            "set": "forward-eval-cases-v2",
            "builder": "benchmarks/probes/2026-12-21-build-forward-eval-v2.py",
            "timestamp": datetime.now(timezone.utc).isoformat(timespec="seconds"),
            "sources": [f"$OVERTURE_LOCAL/{args.release}/theme=places/type=place/*.parquet"],
            "overture_release": args.release,
            "sample_rows": len(rows),
            "sample_modulus": SAMPLE_MODULUS,
            "case_counts": dict(by_style),
            "countries_per_stratum": {style: len(counts) for style, counts in countries.items()},
            "scoring_note": (
                "Self-sampled retrievability and ranking set: every case names a record "
                "the corpus holds and is scored by exact GERS id. It does not measure "
                "source coverage; the independently sourced frozen sets do."
            ),
            "extension": (
                "Extends benchmark-v2-forward-cases-v1 with: control_query (the clean "
                "corpus spelling, to separate 'not retrievable' from 'the mutation broke "
                "it'); request_params (extra /v2/forward parameters the runner must "
                "send); expect_within_rank (read recall at this rank for the stratum); "
                "proximity_assert as defined by proximity-chain-cases-v1."
            ),
        },
        "cases": cases,
    }
    args.output.write_text(json.dumps(document, ensure_ascii=False, indent=1) + "\n")
    print(f"wrote {args.output} ({len(cases)} cases from {len(rows):,} sampled rows)")
    for style, count in by_style.items():
        top = ", ".join(f"{code} {n}" for code, n in countries[style].most_common(4))
        print(f"  {style:14s} {count:4d}  {len(countries[style]):3d} countries  (top: {top})")


if __name__ == "__main__":
    main()
