#!/usr/bin/env python3
"""PROTOTYPE: a few questions with known answers, asked of a local index of
the Randstad box (see .github/workflows/v2-trial-build.yml). Exits 1 when
one is not answered first.

Usage: python scripts/proto_trial_checks.py http://127.0.0.1:8790
"""
import json
import math
import sys
import urllib.parse
import urllib.request

# question, typeahead, kind, words the first answer's name must hold, near (lat, lon), km
CHECKS = [
    ("Amsterdam", False, "locality", "amsterdam", (52.37, 4.89), 10),
    ("Rotterd", True, "locality", "rotterdam", (51.92, 4.48), 10),
    ("Rijksmuseum Amsterdam", False, None, "rijksmuseum", (52.36, 4.885), 3),
    ("Coolsingel Rotterdam", False, "street", "coolsingel", (51.92, 4.478), 2),
    ("Keizersgracht 109, 1015 CJ Amsterdam", False, "address", "keizersgracht 109", (52.3765, 4.887), 0.5),
    ("Keizersgracht 109 Amsterdam", False, "address", "keizersgracht 109", (52.3765, 4.887), 0.5),
    ("1015CJ 109", False, "address", "keizersgracht 109", (52.3765, 4.887), 0.5),
    ("1015 CJ", False, "postcode", "1015cj", (52.3765, 4.887), 1),
    ("Domplein Utrecht", False, None, "domplein", (52.0907, 5.1217), 1),
]


def km(a, b, c, d):
    x = math.radians(d - b) * math.cos(math.radians((a + c) / 2))
    return 6371 * math.hypot(x, math.radians(c - a))


def main() -> int:
    base = sys.argv[1]
    failed = 0
    cases = CHECKS
    if "--no-addresses" in sys.argv[2:]:
        cases = [case for case in cases if case[2] not in ("address", "postcode")]
    for text, typeahead, kind, words, (lat, lon), reach in cases:
        params = {"q": text, "limit": "5", "autocomplete": "true" if typeahead else "false"}
        with urllib.request.urlopen(f"{base}/v2/forward?{urllib.parse.urlencode(params)}", timeout=60) as response:
            body = json.load(response)
        reads = sum(count for count, _ in body["metadata"]["storage"].values())
        first = body["features"][0] if body["features"] else None
        ok = False
        shown = "no answer"
        if first:
            props = first["properties"]
            there = first["geometry"]["coordinates"]
            shown = f"{props.get('name')} ({props.get('feature_type')}, {props.get('locality') or ''})"
            ok = (
                words in (props.get("name") or "").lower().replace(" ", "" if kind == "postcode" else " ")
                and (kind is None or props.get("feature_type") == kind)
                and km(lat, lon, there[1], there[0]) <= reach
            )
        failed += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {text!r}: {shown}, {reads} reads")
    print(f"{len(cases) - failed} of {len(cases)} right")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
