"""Paired township and postal-city queries against a local V2 build."""

import json
import urllib.parse
import urllib.request
from collections import Counter, defaultdict


def sample(db, per_state=20):
    from scripts.proto_export_addresses import postal_alias_column

    # Keep different streets, with no unit ambiguity. Preserve leading ZIP zeroes.
    return db.execute(
        f"""
        WITH candidates AS (
            SELECT id, trim(number) AS house, trim(street) AS road,
                   trim(address_levels[-1].value) AS town, trim(postal_city) AS postal,
                   upper(trim(address_levels[1].value)) AS state, trim(postcode) AS zip
            FROM probes
            WHERE ({postal_alias_column()}) <> '' AND coalesce(trim(unit), '') = ''
              AND regexp_full_match(trim(postcode), '[0-9]{{5}}')
              AND regexp_full_match(trim(address_levels[1].value), '[A-Z]{{2}}')
        ), streets AS (
            SELECT * FROM candidates
            WHERE length(house) + length(road) + greatest(length(town), length(postal), 10) < 180
            QUALIFY row_number() OVER (PARTITION BY state, lower(road) ORDER BY hash(id), id) = 1
        )
        SELECT * FROM streets
        QUALIFY row_number() OVER (PARTITION BY state ORDER BY hash(id), id) <= ?
        ORDER BY state, id
    """,
        [per_state],
    ).fetchall()


def queries(row):
    _, number, road, town, postal, state, zipcode = row
    prefix = f"{number} {road}, "
    other_state = "AZ" if state != "AZ" else "OH"
    other_zip = "10001" if zipcode != "10001" else "90210"
    cases = {
        "township": f"{prefix}{town} {state}",
        "postal": f"{prefix}{postal} {state}",
        "postal_zip": f"{prefix}{postal} {state} {zipcode}",
        "wrong_state": f"{prefix}{postal} {other_state}",
        "unknown_town": f"{prefix}Qzxqville {state}",
        "wrong_zip": f"{prefix}{postal} {state} {other_zip}",
    }
    # Distinguish an unresolvable name from another real locality in the
    # same state. Avoid choosing the source postal city itself.
    cities = {"NJ": ("Newark", "Trenton"), "PA": ("Pittsburgh", "Philadelphia"), "OH": ("Cleveland", "Cincinnati")}
    if state in cities:
        first, second = cities[state]
        other = second if postal.casefold() == first.casefold() else first
        cases["wrong_town"] = f"{prefix}{other} {state}"
    return cases


def run(url, rows):
    # A contradictory query can find a legitimate address elsewhere. Count
    # only the original ID as a leak. Never persist queries or source IDs.
    counts = defaultdict(Counter)
    for row in rows:
        for label, text in queries(row).items():
            query = urllib.parse.urlencode({"q": text, "limit": 10})
            with urllib.request.urlopen(url + "/v2/search?" + query, timeout=60) as response:
                ids = [f.get("id") for f in json.load(response)["features"]]
                reads = int(response.headers["X-Storage-Reads"])
            for state in (row[5], "all"):
                counts[state, label].update(
                    n=1, reads=reads, id_first=int(ids[:1] == [row[0]]), id_ten=int(row[0] in ids[:10])
                )
    if not rows:
        print("CHECK postal sample=0")
    for (state, label), result in sorted(counts.items()):
        print(f"CHECK postal state={state} query={label}", json.dumps(result))
    return counts
