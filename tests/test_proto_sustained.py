"""Check request pacing, quotas, validation and redaction offline."""

from collections import Counter

import pytest

from scripts import proto_sustained as load


@pytest.mark.parametrize("varied,minutes", [(False, 5), (True, 2)])
def test_paced_fixture_mix(varied, minutes):
    calls = list(load.workload(varied))
    assert len(calls) == 120 * minutes
    assert len(set(map(str, calls))) == (240 if varied else 22)
    for start in range(0, len(calls), 120):
        assert Counter(x[1] for x in calls[start:start + 120]) == dict(autocomplete=90, search=18, reverse=12)


def test_varied_empty_and_wrong_generation():
    item = next(load.workload(True))
    body = {"type": "FeatureCollection", "geocoding": {"mode": "suggest", "data_version": "index"},
            "features": []}
    headers = {"X-Data-Version": "index", "X-Storage-Reads": 1, "CF-Ray": "deadbeef-BOS"}

    def get(url):
        return 200, headers, body

    row = load.sample("https://example.test", "index", item, get)
    assert row[-3:] == (1, True, "BOS")
    assert load.sample("https://example.test", "different", item, get)[2] is None


@pytest.mark.parametrize("status,maximum", [(429, 4), (503, 6)])
def test_failures_stop_new_calls_and_never_count_as_fast(status, maximum, capsys):
    pauses = []

    def get(url):
        if url.endswith("/health"):
            return 200, {}, {"status": "ok", "index": "secret/"}
        return status, {}, url

    assert load.run("https://example.test", get=get, pause=pauses.append) == 1
    assert 1 <= len(pauses) <= maximum
    assert set(pauses) == {0.5}
    out = capsys.readouterr().out
    assert f"status={status}" in out
    assert not any(text in out for text in ("secret", "example.test", "p50_ms", "New"))


def test_report_nearest_rank_and_excludes_failures(capsys):
    rows = [("search", 200, i, 1, False, "BOS") for i in range(1, 101)]
    load.report(rows + [("search", 503, None, 0, False, "unknown")])
    text = capsys.readouterr().out
    assert "ok=100" in text and "p50_ms=50 p95_ms=95 p99_ms=99 max_ms=100" in text
    assert "failed=1 status=503" in text
