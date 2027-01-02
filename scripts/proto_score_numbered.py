#!/usr/bin/env python3
"""PROTOTYPE: score the numbered-street set by the address returned, beside
the set's own score.

This historical label-based score is the `rank` column in forward-report.json.
See proto_score_address.py for the separate structured `strict_rank` score.

    scripts/proto_score_numbered.py <cases.json> <results.json> [<results.json> ...]

The set's own score compares the name shown with `expected_name` as index
v8 showed it ("17140 105 AVE"). An index that shows a house number as the
source writes it ("171-40 105 AVE") returns the same address and loses that
score. By address, an answer is right when

- its house number is the expected one once both are folded to letters and
  digits ("171-40" is "17140"),
- the rest of its name is the expected street, word for word, and
- its point is within the case's tolerance of the expected point.

Both scores are printed for every results file, with the cases on which
they disagree, so that neither replaces the other. The held-out part
(sha256(id) % 10 < 3) is counted and never listed.
"""

import hashlib
import json
import math
import re
import sys


def held_out(case_id: str) -> bool:
    return int(hashlib.sha256(case_id.encode()).hexdigest(), 16) % 10 < 3


def split(name: str) -> tuple[str, tuple[str, ...]]:
    """(house number folded, street words) of a name that begins with its number."""
    words = name.casefold().split()
    number = re.sub(r"[^0-9a-z]", "", words[0]) if words else ""
    return number, tuple(words[1:])


def km(lat: float, lon: float, other_lat: float, other_lon: float) -> float:
    x = math.radians(lon - other_lon) * math.cos(math.radians((lat + other_lat) / 2))
    y = math.radians(lat - other_lat)
    return 6371.0 * math.hypot(x, y)


def same_address(case: dict, candidate: dict) -> bool:
    if candidate.get("lat") is None or candidate.get("lon") is None:
        return False
    return (
        split(candidate.get("name") or "") == split(case["expected_name"])
        and km(case["expected_lat"], case["expected_lon"], candidate["lat"], candidate["lon"])
        <= case.get("tolerance_km", 0.2)
    )


def main() -> None:
    cases = {case["id"]: case for case in json.load(open(sys.argv[1]))["cases"]}
    for path in sys.argv[2:]:
        results = [row for row in json.load(open(path))["results"] if row["case_id"] in cases]
        by_name = by_address = by_address_ten = 0
        disagree = []
        for row in results:
            case = cases[row["case_id"]]
            ranks = [
                at
                for at, candidate in enumerate(row.get("candidates") or [], start=1)
                if same_address(case, candidate)
            ]
            first = bool(ranks) and ranks[0] == 1
            by_name += bool(row["found_at_1"])
            by_address += first
            by_address_ten += bool(ranks) and ranks[0] <= 10
            if first != bool(row["found_at_1"]):
                disagree.append(row)
        print(
            f"{path}: {len(results)} cases | by name as v8 showed it: {by_name} first | "
            f"by address: {by_address} first, {by_address_ten} in ten | the two disagree on {len(disagree)}"
        )
        shown = [row for row in disagree if not held_out(row["case_id"])]
        for row in shown[:40]:
            top = (row.get("candidates") or [{}])[0]
            print(
                f"    {row['query']!r}: expected {cases[row['case_id']]['expected_name']!r}, "
                f"first answer {top.get('name')!r}"
            )
        if len(disagree) > len(shown):
            print(f"    and {len(disagree) - len(shown)} in the held-out part, not listed")


if __name__ == "__main__":
    main()
