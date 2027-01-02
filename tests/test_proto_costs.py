"""Check rounding, included usage and cost sensitivities without a cloud account."""

import pytest

from scripts import proto_costs as costs


def test_blend_prices_attempts_and_cpu_once_per_request():
    load = costs.blend()
    assert load.cpu_ms == 13.25
    assert load.ops == pytest.approx(0.75 * 103 / 129 + 0.15 * 9552 / 420 + 0.1 * 268 / 88)
    assert costs.Load(10, 5).per_thousand() == pytest.approx(0.004)
    assert costs.monthly(100_000, load) == pytest.approx({
        "plan": 5, "requests": 0, "cpu": 0.195, "storage": 119 * 0.0185,
        "writes": 0, "reads": 3 * 0.36,
    })


def test_only_r2_rounds_up_and_verification_can_cross_the_boundary():
    # 30,000 requests at 333 attempts each leave room for 10,000 more reads.
    assert costs.monthly(1_000, costs.Load(333, 0), builds=1)["reads"] == 0
    assert costs.monthly(1_000, costs.Load(333, 0), builds=2)["reads"] == 0.36
    charged = costs.monthly(350_000, costs.Load(0, 3), copy_days=37, storage_rate=0.015)
    assert charged["requests"] == pytest.approx(0.15)
    assert charged["cpu"] == pytest.approx(0.03)
    assert charged["storage"] == pytest.approx(70 * 0.015)


def test_exhausted_allowances_do_not_charge_the_subscription_twice():
    charges = costs.monthly(0, costs.Load(0, 0), included=False)
    assert charges == pytest.approx({
        "plan": 0, "requests": 0, "cpu": 0, "storage": 129 * 0.0185,
        "writes": 4.5, "reads": 0.36,
    })
    assert costs.monthly(0, costs.Load(0, 0), included=False, builds=0)["writes"] == 0


@pytest.mark.parametrize("flag,value", [("--cpu-ms", "nan"), ("--ops", "inf"),
                                        ("--daily", "-1"), ("--copy-days", "-5")])
def test_invalid_inputs_fail(monkeypatch, flag, value):
    monkeypatch.setattr("sys.argv", ["proto_costs", flag, value])
    with pytest.raises(SystemExit, match="2"):
        costs.main()
