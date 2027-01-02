"""Exercise V2 dashboard thresholds and safe rendering with synthetic hourly rows."""

from datetime import datetime, timedelta, timezone

import pytest

from scripts import proto_dashboard as dashboard

NOW = datetime(2027, 1, 2, 1, 37, tzinfo=timezone.utc)


def row(age, **changes):
    item = dict.fromkeys(dashboard.COLUMNS, 0)
    item.update(endpoint="search", hour=(NOW - timedelta(hours=age)).strftime("%Y-%m-%d %H:00:00"),
                points="25", successes="22", requests="150", p95=500, peak=75)
    item.update(changes)
    return item


@pytest.mark.parametrize("metrics,signal", [
    (dict(p95=10000), "slow p95"),
    (dict(failures=3, errors=9), "high 5xx"),
    (dict(r2=15000), "R2 operations"),
    (dict(peak=110), "Wasm memory"),
    (dict(r2=100000, requests=5000), "R2 volume"),
])
def test_sustained_alerts_across_midnight_and_run_boundaries(metrics, signal, capsys):
    assert dashboard.report([row(6, **metrics), row(7, **metrics)], NOW) == 1
    assert signal in capsys.readouterr().out
    assert dashboard.report([row(2, **metrics), row(1, endpoint="reverse", **metrics)], NOW) == 0
    assert dashboard.report([row(2, **metrics), row(4, **metrics)], NOW) == 0
    assert dashboard.report([row(1, **metrics), row(0, **metrics)], NOW) == 0
    assert dashboard.report([row(8, **metrics), row(9, **metrics)], NOW) == 0


def test_sparse_latency_and_error_samples_and_missing_telemetry(capsys):
    low = dict(points=10, successes=5, p95=19000, failures=4, errors=80, r2=20000)
    assert dashboard.report([row(1, **low), row(2, **low)], NOW) == 0
    assert dashboard.report([row(1, successes=0, p95=12000, private="secret")], NOW) == 0
    output = capsys.readouterr().out
    assert "secret" not in output and "12000" not in output and "—" in output
    assert dashboard.report([], NOW) == 1
    assert dashboard.report([row(14)], NOW) == 1
    assert "No recent V2 telemetry" in capsys.readouterr().out


def test_query_and_output_are_restricted(monkeypatch, capsys):
    assert "blob5 = 'custom'" in dashboard.SQL and "_sample_interval" in dashboard.SQL
    monkeypatch.setattr(dashboard, "query", lambda: [row(1, endpoint="::error::private")])
    assert dashboard.main() == 1

    def unavailable():
        raise OSError("private")

    monkeypatch.setattr(dashboard, "query", unavailable)
    assert dashboard.main() == 1
    assert "private" not in capsys.readouterr().out
