"""Offline V2 retention review. No account or network."""
from datetime import datetime, timezone

import pytest

from scripts import proto_retention as retention

NOW = datetime(2027, 1, 20, tzinfo=timezone.utc)
DEPLOYED, ACTIVE, PREVIOUS, PENDING, ROLLBACK, OLD, FAILED = [
    f"candidates/2026-12-16.0.{i}.1/" for i in range(1, 8)
]


def entry(key, day=1):
    return dict(Key=key, Size=10, LastModified=f"2027-01-{day:02d}T00:00:00Z")


@pytest.fixture
def evidence():
    prefix_list = [DEPLOYED, ACTIVE, PREVIOUS, PENDING, ROLLBACK, OLD]
    objects = [entry(p + name) for p in prefix_list for name in sorted(retention.COMPLETE)]
    objects.extend([entry(FAILED + "claim.json"), entry(FAILED + "postings.bin"),
                    entry(retention.ACTIVE), entry("unrelated/meta.json"),
                    entry("candidates/unknown/claim.json")])
    state = dict(bucket=retention.BUCKET, deployed=[DEPLOYED], pending=[PENDING],
                 rollback=[ROLLBACK], failed=[FAILED],
                 pointer=dict(version=1, prefix=ACTIVE, previous=PREVIOUS))
    return {"Contents": objects}, state


def test_classification_and_totals(evidence):
    listing, _ = evidence
    report = retention.plan(*evidence, now=NOW)
    review = {r["prefix"] for r in report["groups"] if r["status"] == "review"}
    assert review == {OLD, FAILED}
    assert report["bytes"]["review"] == (len(retention.COMPLETE) + 2) * 10
    assert sum(report["bytes"].values()) == len(listing["Contents"]) * 10
    assert any(r["prefix"] is None and r["objects"] == 3 and r["status"] == "hold"
               for r in report["groups"])


def test_most_recent_object_and_ambiguous_generations_are_held(evidence):
    listing, state = evidence
    listing["Contents"].append(entry(FAILED + "extra"))
    old = next(obj for obj in listing["Contents"] if obj["Key"] == OLD + "verified.json")
    old.update(entry(old["Key"], 14))
    assert retention.plan(*evidence, now=NOW)["bytes"]["review"] == 0
    listing["Contents"].pop()
    state["failed"] = []
    assert retention.plan(*evidence, now=NOW)["bytes"]["review"] == 0
    state["failed"] = [FAILED]
    state["pending"].append(FAILED)
    assert retention.plan(*evidence, now=NOW)["bytes"]["review"] == 0


def test_absent_pointer_requires_confirmed_fallback(evidence):
    listing, state = evidence
    state["pointer"] = None
    with pytest.raises(ValueError, match="pointer"):
        retention.plan(*evidence, now=NOW)
    listing["Contents"] = [o for o in listing["Contents"] if o["Key"] != retention.ACTIVE]
    report = retention.plan(*evidence, now=NOW)
    assert any(r["prefix"] == DEPLOYED and r["status"] == "hold" for r in report["groups"])
    state["deployed"] = []
    with pytest.raises(ValueError, match="deployed"):
        retention.plan(*evidence, now=NOW)


@pytest.mark.parametrize("change", [
    lambda listing, state: listing.update(IsTruncated=True),
    lambda listing, state: listing.update(Name="geocoder-shards"),
    lambda listing, state: listing["Contents"].append(listing["Contents"][0]),
    lambda listing, state: state.update(bucket="geocoder-shards"),
    lambda listing, state: state["pending"].append("candidates/*"),
    lambda listing, state: listing["Contents"].pop(0),
])
def test_ambiguous_inputs_stop_the_plan(evidence, change):
    change(*evidence)
    with pytest.raises(ValueError):
        retention.plan(*evidence, now=NOW)
