"""Generate a separate completed-name check from the repo's frozen Wikidata sample.

From the repository root, redirect stdout to a file and run
proto_run_fair_typeahead.py on that file with autocomplete=false.
Only the name and Wikidata coordinates are used. No inferred Foursquare
matches, GERS IDs, or geocoder results enter the labels.
"""
import json
import re
import sys
import unicodedata
from pathlib import Path

BENCH = Path("benchmarks")


def normalized(name):
    text = unicodedata.normalize("NFKD", name.casefold())
    return re.sub(r"[\W_]+", " ", "".join(c for c in text if not unicodedata.combining(c))).strip()


def cases():
    seen = set()
    for suite in ("typeahead-fair-cases-v1", "typeahead-fair-cases-v2",
                  "v2-forward-gold-cases-v1", "everyday-poi-tripwire-cases-v1",
                  "feature-in-place-cases-v1", "division-eval-cases-v1", "forward-eval-cases-v2"):
        for case in json.loads((BENCH / f"{suite}.json").read_text())["cases"]:
            for key in ("name", "query", "expected_name"):
                if case.get(key):
                    seen.add(normalized(case[key]))
    with (BENCH / "sidecar-phase0-foursquare-wikidata-entities-v1.jsonl").open() as source:
        for line in source:
            row = json.loads(line)
            if row["latitude"] is None or row["longitude"] is None:
                continue
            name = row["names"][0]
            key = normalized(name)
            if not key or key in seen:
                continue
            seen.add(key)
            yield {
                "id": row["wikidata_qid"], "group": "place", "style": "submitted",
                "name": name, "query": name, "names": row["names"],
                "lat": row["latitude"], "lon": row["longitude"], "tolerance_km": 5.0,
            }


if __name__ == "__main__":
    json.dump({"cases": list(cases())}, sys.stdout, ensure_ascii=False, indent=2)
