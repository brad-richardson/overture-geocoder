"""Service timings must exclude failures and avoid logging query data."""

from urllib.parse import parse_qs, urlsplit

import pytest

from scripts import proto_service_baseline as baseline

ORIGIN = "https://example.test"
VERSION = "private-generation"
CASES = {case.params["q"]: case for *_, case in baseline.fixtures() if case}


def fixture(url):
    if url == ORIGIN + "/health":
        return 200, {}, {"status": "ok", "index": VERSION + "/"}
    route = urlsplit(url).path.split("/")[-1]
    query = parse_qs(urlsplit(url).query).get("q", [""])[0]
    headers = {"X-Storage-Reads": "1", "X-Data-Version": VERSION, "CF-Ray": "1234abcd-BOS"}
    meta = {"data_version": VERSION}
    if route != "reverse":
        meta["mode"] = "suggest" if route == "autocomplete" else "search"
    features = []
    if query not in baseline.HARD:
        hit = {"layer": "address"}
        point = [0, 0]
        if case := CASES.get(query):
            hit.update(name=case.name, street=case.name, country_code=case.country,
                       housenumber=case.number, layer=case.layer)
            point = [case.near[1], case.near[0]]
        features.append({"properties": {"geocoding": hit},
                         "geometry": {"type": "Point", "coordinates": point}})
    return 200, headers, {"type": "FeatureCollection", "geocoding": meta, "features": features}


def test_two_passes_report_only_counters_and_site(capsys):
    calls = []

    def get(url):
        calls.append(url)
        return fixture(url)

    assert baseline.run(ORIGIN + "/", get) == 0
    output = capsys.readouterr().out
    count = len(list(baseline.fixtures()))
    assert len(calls) == 1 + 2 * count
    assert calls[1:count + 1] == calls[count + 1:]
    for phase in ("first", "repeat"):
        assert f"{phase} hard ok=2 empty=2" in output
        assert f"{phase} control ok=1 empty=0" in output
    assert "sites=BOS" in output
    assert not any(value in output for value in (ORIGIN, VERSION, "1234abcd", "Castro", "Westerville"))


@pytest.mark.parametrize("failure", ["generation", "control", "reads", "transport", 503, 429])
def test_failed_request_never_improves_timing(failure, capsys):
    calls = []

    def get(url):
        status, headers, body = fixture(url)
        if "Castro" in url:
            calls.append(url)
            if failure == "generation":
                headers["X-Data-Version"] = "wrong"
            elif failure == "control":
                body["features"][0]["properties"]["geocoding"]["housenumber"] = "89"
            elif failure == "reads":
                headers["X-Storage-Reads"] = "-1"
            elif failure == "transport":
                raise OSError(url)
            else:
                return failure, {}, url
        headers["CF-Ray"] = "private"
        return status, headers, body

    assert baseline.run(ORIGIN, get) == 1
    output = capsys.readouterr().out
    assert "control failed" in output and "control ok" not in output
    assert "private" not in output and "Castro" not in output
    assert len(calls) == (1 if failure == 429 else 2)
