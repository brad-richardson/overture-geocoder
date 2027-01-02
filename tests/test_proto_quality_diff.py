import io
import json
from urllib.parse import parse_qs, urlsplit

import pytest

from scripts import proto_postal_checks as postal
from scripts.proto_quality_diff import compare, summary


def report(*rows, digest="abc", version=1):
    return {
        "written-address": {
            "cases_sha256": digest,
            "strict_version": version,
            "rows": [{"rank": r, "strict_rank": s, "reads": n, "retained": t} for r, s, n, t in rows],
        }
    }


def test_same_topline_can_hide_a_loss_and_new_expensive_query(capsys):
    old = report((1, 1, 99, True), (None, None, 100, False), (1, 1, 1, True))
    new = report((2, None, 100, True), (1, 1, 200, True), (1, None, 1, False))
    result = compare(old, new)
    suite = result["written-address"]
    assert suite["rank"]["first"] == {"gains": [1], "losses": [0], "retained_losses": [0]}
    assert suite["strict_rank"]["ten"] == {"gains": [1], "losses": [0, 2], "retained_losses": [0]}
    assert suite["reads"]["new_expensive"] == [0]
    assert suite["reads"]["largest_increases"][0] == {"case": 1, "extra": 100}
    assert suite["reads"]["after"] == {"p95": 200, "total": 301, "expensive": 2}
    summary(result)
    assert "2 → 2 (+1, −1" in capsys.readouterr().out


def test_never_pair_different_fixtures_or_strict_scores():
    row = (1, 1, 10, True)
    new = report(row)
    for old in ({}, report(row, digest="def"), report(row, row), report(row, digest=None)):
        assert "skipped" in compare(old, new)["written-address"]
    for version in (None, 2):
        suite = compare(report(row, version=version), new)["written-address"]
        assert "rank" in suite and "strict_rank" not in suite


def test_postal_sample_requires_distinct_township_and_postal_city():
    duckdb = pytest.importorskip("duckdb")
    with duckdb.connect() as db:
        db.execute("""
            CREATE TABLE probes AS
            SELECT id, 'US' AS country, [{'value':'NJ'}, {'value':'Hamilton Township'}] AS address_levels,
                   postal_city, 'Main Street' AS street, '12' AS number, unit, postcode
            FROM (VALUES ('a', 'Trenton', NULL, '08610'), ('b', 'Trenton', 'B', '08610'),
                         ('c', 'Hamilton Township', '', '08610'), ('d', ' ', '', '08610'),
                         ('e', 'Trenton', '', NULL)) rows(id, postal_city, unit, postcode)
        """)
        rows = postal.sample(db)
    assert rows == [("a", "12", "Main Street", "Hamilton Township", "Trenton", "NJ", "08610")]
    cases = postal.queries(rows[0])
    assert cases["postal_zip"].endswith("Trenton NJ 08610")
    assert cases["wrong_town"].endswith("Newark NJ")
    assert cases["wrong_zip"].endswith("Trenton NJ 10001")


def test_postal_controls_count_source_id_only_and_never_log_input(monkeypatch, capsys):
    row = ("source-id", "12", "Main Street", "Town TWP", "Postal", "OH", "43000")

    def answer(url, timeout):
        q = parse_qs(urlsplit(url).query)["q"][0]
        features = [{"id": "other"}]
        if q == postal.queries(row)["postal"]:
            features.append({"id": row[0]})
        response = io.StringIO(json.dumps({"features": features}))
        response.headers = {"X-Storage-Reads": "11"}
        return response

    monkeypatch.setattr(postal.urllib.request, "urlopen", answer)
    results = postal.run("http://localhost", [row])
    assert results["all", "postal"] == {"n": 1, "id_first": 0, "id_ten": 1, "reads": 11}
    assert results["OH", "wrong_state"]["id_ten"] == 0
    out = capsys.readouterr().out
    assert "source-id" not in out and "Main Street" not in out
