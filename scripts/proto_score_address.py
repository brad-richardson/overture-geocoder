"""Strict target fidelity for the four frozen v1 address suites.

Require the right layer, country, nearby coordinates and complete street,
plus a structured house number for addresses. Check every known nonempty
unit and postcode, even when the query omits them. A sibling unit may be
a useful answer to a building query and still miss this particular target.
GERS identity alone earns no credit. Bump STRICT_VERSION when rules change.
"""

import re
import unicodedata

from scripts.benchmark_v2_forward import _normalize_street, feature_point, haversine_km

STRICT_VERSION = 1


def _expected(suite, case):
    """Recover components from frozen source fields or the original display order."""
    name = case["expected_name"]
    if case["expected_feature_type"] == "street":
        return name, "", "", ""
    if suite == "written-address":
        street, number, unit, postcode, _, _ = case["strata"]["stored"].split(" | ")
        return street, number, unit, postcode
    # These two suites froze the shown name, with one token for the number.
    # Looking for the first digit would misread streets such as 6 DE JULIO DE 1784.
    if case["strata"]["country"] in {"US", "AU", "CA", "NZ", "FR", "LU"}:
        number, street = name.split(" ", 1)
    else:
        street, number = name.rsplit(" ", 1)
    postcode = case["query"].split()[-1] if case["query_style"] == "addr_postcode" else ""
    return street, number, "", postcode


def normalize_part(value):
    # Keep digit groups distinct, e.g. 1-23, 12-3 and 123 are different.
    return " ".join(unicodedata.normalize("NFKC", value or "").casefold().split())


def _same_number(suite, case, expected, observed):
    expected, observed = normalize_part(expected), normalize_part(observed)
    if expected == observed:
        return bool(expected)
    # Only this set froze New York's hyphenated numbers as compact digits
    # (v8 displayed 171-40 as 17140). Preserve the block/lot boundary.
    return (
        suite == "numbered-street-address"
        and case["strata"]["country"] == "US"
        and case["strata"]["town"] == "New York"
        and expected.isdecimal()
        and re.fullmatch(r"\d+-\d{2}", observed) is not None
        and observed.replace("-", "") == expected
    )


def _reason(suite, case, expected, feature):
    street, number, unit, postcode = expected
    result = feature["properties"]["geocoding"]
    layer = case["expected_feature_type"]
    if result["layer"] != layer:
        return "layer"
    if result.get("country_code") != case["strata"]["country"]:
        return "country"
    point = feature_point(feature)
    tolerance = case["tolerance_km"]
    if suite == "written-address" and layer == "street":
        tolerance = min(tolerance, 0.3)  # Same UK street threshold as the original score.
    if not point or haversine_km(case["expected_lat"], case["expected_lon"], *point) > tolerance:
        return "distance"
    actual = result.get("name" if layer == "street" else "street")
    if not actual or _normalize_street(street) != _normalize_street(actual):
        return "street"
    if layer == "address" and not _same_number(suite, case, number, result.get("housenumber")):
        return "housenumber"
    if unit and normalize_part(unit) != normalize_part(result.get("unit")):
        return "unit"
    if postcode and normalize_part(postcode) != normalize_part(result.get("postcode")):
        return "postcode"
    return "ok"


def strict_rank(suite, case, features):
    """Return the first matching rank (one-based or None) and the *top* result's reason."""
    expected = _expected(suite, case)
    reason = "no_result"
    for rank, feature in enumerate(features, 1):
        outcome = _reason(suite, case, expected, feature)
        if rank == 1:
            reason = outcome
        if outcome == "ok":
            return rank, reason
    return None, reason
