import io
import json

import pytest

from scripts import proto_forward_checks as checks
from scripts.proto_score_address import strict_rank

WRITTEN = {
    "expected_feature_type": "address",
    "expected_gers_id": "target",
    "house_number": "6-15",
    "expected_lat": 35,
    "expected_lon": 139,
    "tolerance_km": 0.05,
    "query": "里中町三丁目６－１５",
    "expected_name": "里中町三丁目 6-15",
    "strata": {"country": "JP", "stored": "里中町三丁目 | 6-15 | B | 01234 | Town | Region"},
}


def hit(**fields):
    result = {
        "layer": "address",
        "country_code": "JP",
        "street": "里中町三丁目",
        "housenumber": "６－１５",
        "name": "里中町三丁目 6-15",
        "unit": "b",
        "postcode": "01234",
    }
    result.update(fields)
    return {"geometry": {"coordinates": [139, 35]}, "properties": {"geocoding": result}, "id": "target"}


@pytest.mark.parametrize(
    "field,wrong",
    [
        ("layer", "street"),
        ("country_code", "TW"),
        ("street", "里中町二丁目"),
        ("housenumber", "615"),
        ("housenumber", "61-5"),
        ("housenumber", "6-15-1"),
        ("housenumber", None),
        ("postcode", "1234"),
        ("postcode", None),
        ("unit", "A"),
        ("unit", None),
    ],
)
def test_same_id_and_label_do_not_excuse_component_mismatch(field, wrong):
    first = hit(**{field: wrong})
    correct = dict(hit(), id="new-id")
    reason = "country" if field == "country_code" else field
    assert strict_rank("written-address", WRITTEN, [first, correct]) == (2, reason)


def test_distance_and_no_result():
    assert strict_rank("written-address", WRITTEN, []) == (None, "no_result")
    far = dict(hit(), geometry={"coordinates": [139, 35.001]})
    assert strict_rank("written-address", WRITTEN, [far]) == (None, "distance")


def test_address_display_order_and_postcode():
    case = dict(WRITTEN, expected_name="6 DE JULIO DE 1784 14", query_style="addr_city", strata={"country": "UY"})
    feature = hit(street="6 DE JULIO DE 1784", country_code="UY", housenumber="14")
    assert strict_rank("address-eval", case, [feature]) == (1, "ok")
    case = dict(
        case,
        expected_name="14 Main Street",
        query_style="addr_postcode",
        query="14 Main Street Boston MA 02118",
        strata={"country": "US"},
    )
    feature = hit(street="Main St", country_code="US", housenumber="14", postcode="02119")
    assert strict_rank("address-eval", case, [feature]) == (None, "postcode")


def test_full_street_with_embedded_comma():
    case = dict(WRITTEN, expected_name="Südstraße,Rodt 17", query_style="addr_city", strata={"country": "BE"})
    full = hit(country_code="BE", street="Südstraße,Rodt", housenumber="17")
    partial = hit(country_code="BE", street="Südstraße", housenumber="17")
    assert strict_rank("address-eval", case, [partial, full]) == (2, "street")


def test_v8_compact_number_exception_only_for_new_york_with_two_trailing_digits():
    case = dict(
        WRITTEN,
        expected_name="17140 105 AVE",
        query_style="written_ending",
        strata={"country": "US", "town": "New York"},
    )
    correct = hit(street="105 Ave", housenumber="171-40", country_code="US")
    wrong = hit(street="105 Ave", housenumber="17-140", country_code="US")
    assert strict_rank("numbered-street-address", case, [wrong, correct]) == (2, "housenumber")
    case["strata"]["town"] = "Miami"
    assert strict_rank("numbered-street-address", case, [correct]) == (None, "housenumber")


def test_street_fallback_requires_complete_street_name_and_layer():
    case = dict(WRITTEN, expected_name="High Road", expected_feature_type="street")
    features = [hit(layer="street", name="High Lane"), hit(name="High Road"), hit(layer="street", name="High Rd")]
    assert strict_rank("missing-house-number", case, features) == (3, "street")


def test_report_retains_legacy_score_and_records_first_failure(monkeypatch, tmp_path):
    def search(url, timeout):
        assert "/v2/search?" in url and "debug=1" in url
        return io.StringIO(
            json.dumps(
                {
                    "features": [hit(street="Wrong Street"), hit()],
                    "debug": {"storage": {"cells": [2, 128]}, "rounds": 1, "pass_reads": [2]},
                }
            )
        )

    monkeypatch.setattr(checks, "SUITES", ("written-address",))
    monkeypatch.setattr(checks, "cases_for", lambda suite: [WRITTEN])
    monkeypatch.setattr(checks.urllib.request, "urlopen", search)
    report = tmp_path / "forward-report.json"
    checks.run("http://localhost", matched={"target"}, report=report)
    suite = json.loads(report.read_text())["written-address"]
    assert suite["strict_version"] == 1
    assert suite["rows"] == [
        {
            "rank": 1,
            "strict_rank": 2,
            "strict_reason": "street",
            "retained": True,
            "reads": 2,
            "storage": {"cells": [2, 128]},
            "rounds": 1,
            "pass_reads": [2],
        }
    ]
    assert "Wrong Street" not in report.read_text()


def test_release_sample_preserves_marker_and_counts_street_fallback_separately():
    from scripts.proto_integrated import first_components

    first = hit(city="Taipei", street="Example", housenumber="１２號")
    assert first_components([first], "Example", "12號", "Taipei")["street_town_number_first"] == 1
    assert first_components([first], "Example", "12", "Taipei")["street_town_number_first"] == 0
    street = hit(layer="street", name="Example", city="Taipei")
    assert first_components([street], "Example", "12", "Taipei") == {
        "address_first": 0,
        "street_first": 1,
        "street_town_first": 1,
        "street_town_number_first": 0,
    }
    assert first_components([], "Example", "12", "Taipei")["street_town_first"] == 0
