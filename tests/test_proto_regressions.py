"""World regression checks against a simulated V2 endpoint."""

from contextlib import nullcontext
from urllib.parse import parse_qs, urlsplit

import pytest

from scripts import proto_integrated, proto_publish, proto_regressions as checks

ORIGIN = "https://example.test"
VERSION = "private-index"


def fixture(case, mutate=lambda *_: None):
    def get(url):
        if url == ORIGIN + "/health":
            return 200, {}, dict(index=VERSION + "/", status="ok")
        assert parse_qs(urlsplit(url).query)["q"] == [case.params["q"]]
        assert url.startswith(ORIGIN + ("/v2/autocomplete?" if case.suggest else "/v2/search?"))
        headers = {"X-Storage-Reads": "1", "X-Data-Version": VERSION}
        lat, lon, _ = case.near
        hit = dict(layer=case.layer, country_code=case.country, name=case.name, street=case.name,
                   housenumber="７號" if case.country == "TW" else case.number)
        feature = dict(properties=dict(geocoding=hit), geometry=dict(type="Point", coordinates=[lon, lat]))
        meta = dict(mode="suggest" if case.suggest else "search", data_version=VERSION)
        body = dict(type="FeatureCollection", features=[] if case.layer == "empty" else [feature], geocoding=meta)
        mutate(headers, body, feature)
        return 200, headers, body
    return get


def test_all_cases_and_sanitized_output(capsys):
    for case in checks.CASES:
        assert checks.run(ORIGIN, fixture(case), [case]) == 0
    output = capsys.readouterr().out
    assert output.count("ok logical_reads") == len(checks.CASES)
    assert all(s not in output for s in [VERSION, ORIGIN, "Berlin", "Sydney", "Washington", "東京"])


@pytest.mark.parametrize("label,mutate", [
    ("excluded_bbox", lambda h, b, f: b["features"].append(f)),
    ("accent_prefix", lambda h, b, f: h.update({"X-Storage-Reads": "2"})),
    ("number_marker", lambda h, b, f: f["properties"]["geocoding"].update(housenumber="7")),
    ("number_first", lambda h, b, f: f["properties"]["geocoding"].update(country_code="CA")),
    ("street", lambda h, b, f: f["geometry"].update(coordinates=[1, 2])),
    ("poi_bbox", lambda h, b, f: f["geometry"].update(coordinates=[float("nan"), 2])),
    ("opera_house", lambda h, b, f: f["geometry"].update(coordinates=[151.22986, -33.91770])),
    ("eiffel", lambda h, b, f: f["geometry"].update(coordinates=[2.32526, 48.82154])),
    ("eiffel", lambda h, b, f: f["properties"]["geocoding"].update(layer="building")),
    ("eiffel", lambda h, b, f: h.update({"X-Data-Version": "new"})),
    ("locality", lambda h, b, f: b.update(features=[])),
])
def test_wrong_top_result_or_contract_fails(label, mutate):
    case = next(c for c in checks.CASES if c.label == label)
    assert checks.run(ORIGIN, fixture(case, mutate), [case]) == 1


def test_known_miss_advisory_but_service_error_fails(capsys):
    case = next(c for c in checks.CASES if c.advisory)
    get = fixture(case, lambda h, b, f: f["geometry"].update(coordinates=[1, 2]))
    assert checks.run(ORIGIN, get, [case]) == 0
    assert "known_miss" in capsys.readouterr().out

    def failed(url):
        if "/health" in url:
            return get(url)
        raise OSError("private " + url)

    assert checks.run(ORIGIN, failed, [case]) == 1
    assert "private" not in capsys.readouterr().out


def test_regression_stops_candidate_verification(monkeypatch):
    monkeypatch.setattr(proto_publish, "local_server", lambda index: nullcontext(ORIGIN))
    monkeypatch.setattr(proto_integrated, "public_checks", lambda url: None)
    monkeypatch.setattr(checks, "run", lambda url: 1)
    with pytest.raises(ValueError, match="regressions"):
        proto_publish.canary("world")
