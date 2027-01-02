"""Exercise the scheduled V2 probes without sending network requests."""

import pytest

from scripts import proto_monitor as monitor

ORIGIN = "https://example.test"
INDEX = "candidates/private"


def fixture(url):
    if url == ORIGIN + "/health":
        return 200, {}, {"status": "ok", "index": INDEX + "/"}
    if "/autocomplete?" in url:
        hit = {"layer": "division", "name": "Rotterdam"}
        mode, reads = "suggest", 1
    elif "/search?" in url:
        hit = {"layer": "address", "street": "Keizersgracht", "housenumber": "109"}
        mode, reads = "search", 12
    elif "/reverse?" in url:
        hit = {"layer": "address", "city": "Amsterdam", "distance": 0.043}
        mode, reads = "reverse", 5
    else:
        pytest.fail("unexpected probe")
    hit["country_code"] = "NL"
    return (
        200,
        {"X-Data-Version": INDEX, "X-Storage-Reads": str(reads)},
        {
            "type": "FeatureCollection",
            "geocoding": {"mode": mode, "data_version": INDEX},
            "features": [{"properties": {"geocoding": hit}}],
        },
    )


def test_success_reports_only_labels_and_numbers(capsys):
    assert monitor.run(ORIGIN + "/", fixture) == 0
    output = capsys.readouterr().out
    assert output.count("ok status=200") == 4
    assert "logical_reads=12" in output
    for sensitive in (ORIGIN, INDEX, "Rotterdam", "Keizersgracht", "Amsterdam", "52.3765"):
        assert sensitive not in output


def test_all_probes_attempted_without_printing_exception_or_response(capsys):
    def fail(url):
        if "/health" in url:
            raise OSError("private " + url)
        if "/autocomplete" in url:
            return 429, {}, "private"
        if "/search" in url:
            return 200, {"X-Storage-Reads": "private", "X-Data-Version": INDEX}, {}
        return 503, {}, "private"

    assert monitor.run(ORIGIN, fail) == 1
    output = capsys.readouterr().out
    assert "transport_error" in output and "invalid_response" in output
    assert "status=429" in output and "status=503" in output
    assert "private" not in output and ORIGIN not in output


@pytest.mark.parametrize(
    "label,problem",
    [
        ("autocomplete", "mode"),
        ("autocomplete", "reads"),
        ("search", "number"),
        ("search", "generation"),
        ("search", "empty"),
        ("reverse", "distance"),
        ("reverse", "nan"),
    ],
)
def test_200_is_insufficient(label, problem, capsys):
    def mutate(url):
        status, headers, body = fixture(url)
        if url == ORIGIN + monitor.PROBES[label]:
            hit = body["features"][0]["properties"]["geocoding"]
            if problem == "mode":
                body["geocoding"]["mode"] = "search"
            elif problem == "reads":
                headers["X-Storage-Reads"] = "2"
            elif problem == "number":
                hit["housenumber"] = "111"
            elif problem == "generation":
                headers["X-Data-Version"] = body["geocoding"]["data_version"] = "next"
            elif problem == "empty":
                body["features"] = []
            else:
                hit["distance"] = 0.3 if problem == "distance" else float("nan")
        return status, headers, body

    assert monitor.run(ORIGIN, mutate) == 1
    expected = "generation_mismatch" if problem == "generation" else "invalid_response"
    assert expected in capsys.readouterr().out


def test_invalid_origins_never_send_requests_or_print_supplied_values(capsys):
    for origin in (
        "http://example.test",
        "https://example.test?oops",
        ORIGIN + "/path",
        "https://user:password@example.test",
        "https://[bad",
        ORIGIN + ":99999",
    ):
        assert monitor.run(origin, lambda url: pytest.fail("unexpected request")) == 1
    assert set(capsys.readouterr().out.splitlines()) == {"invalid_origin"}
    assert monitor.valid_origin("http://127.0.0.1:8787")
