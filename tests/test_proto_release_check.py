"""The one-release rule of the v2 monthly build (scripts/proto_release_check.py)."""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

import yaml

ROOT = Path(__file__).parents[1]
_spec = importlib.util.spec_from_file_location(
    "proto_release_check", ROOT / "scripts/proto_release_check.py"
)
check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check)

NOW = "2026-12-16.0"
OLD = "2026-11-18.0"


def all_from(release):
    return {part: release for part in check.PARTS}


def test_one_release_everywhere_passes():
    assert check.problems(None, NOW, all_from(NOW)) == []
    assert check.problems(NOW, NOW, all_from(NOW)) == []


def test_a_release_other_than_v1s_stops_the_build():
    found = check.problems(NOW, OLD, all_from(NOW))
    assert found and "v1's id index is built from 2026-11-18.0" in found[0]


def test_one_part_from_another_release_stops_the_build():
    inputs = all_from(NOW)
    inputs["theme=addresses/type=address"] = "2026-07-22.0"
    found = check.problems(None, NOW, inputs)
    assert len(found) == 1 and "theme=addresses/type=address" in found[0]


def test_a_part_gone_from_the_public_bucket_stops_the_build():
    inputs = all_from(OLD)
    inputs["theme=base/type=water"] = None
    found = check.problems(None, OLD, inputs)
    assert len(found) == 1 and "not in the public bucket" in found[0]


def test_v1_must_say_its_release():
    assert check.problems(None, None, {})
    assert check.problems(None, "unknown", {})


def test_the_workflow_runs_the_check_before_any_fetch_and_only_by_hand():
    text = (ROOT / ".github/workflows/v2-monthly-build.yml").read_text()
    assert "workflow_dispatch:" in text
    for trigger in ("schedule:", "push:", "pull_request"):
        assert trigger not in text
    assert "uses: ./.github/workflows/v2-world-trial.yml" in text
    assert "environment: v2-switch" in text and "required_reviewers" in text
    assert "needs.verify.result == 'success'" in text
    world = (ROOT / ".github/workflows/v2-world-trial.yml").read_text()
    assert world.index("proto_release_check.py") < world.index("Fetch all address files")
    assert "github.event_name == 'workflow_dispatch' && inputs.stage_candidate" in world
    assert world.index("Check the integrated index") < world.index("proto_publish stage")
    # No delete of any kind, and nothing of v1's.
    for word in (" rm ", "s3 rb", "delete", "geocoder-shards", "wrangler"):
        assert word not in text


def test_reusing_a_candidate_skips_the_build_and_still_needs_approval():
    workflow = yaml.safe_load((ROOT / ".github/workflows/v2-monthly-build.yml").read_text())
    jobs = workflow["jobs"]
    assert jobs["build"]["if"] == "inputs.operation == 'verify' || inputs.operation == 'activate'"
    assert jobs["verify"]["needs"] == "build"
    inspect = jobs["inspect"]
    assert inspect["needs"] == "preflight"
    assert inspect["if"] == "inputs.operation == 'inspect' || inputs.operation == 'promote'"
    assert "proto_publish inspect" in inspect["steps"][-1]["run"]
    switch = jobs["switch"]
    assert switch["environment"] == "v2-switch" and "inspect" in switch["needs"]
    assert "(.reviewers | length) > 0" in switch["steps"][0]["run"]
    assert "inputs.operation == 'inspect'" not in switch["if"]
    assert "inputs.operation == 'promote' && needs.inspect.result == 'success'" in switch["if"]
    assert "needs.inspect.outputs.snapshot != ''" in switch["if"]
    step = switch["steps"][-1]
    assert step["env"]["SNAPSHOT"] == "${{ needs.inspect.outputs.snapshot }}"
    assert 'promote --prefix "$CANDIDATE" --snapshot "$SNAPSHOT"' in step["run"]

    # In particular, a forgotten operation must not turn a prefix into a fresh build.
    preflight = jobs["preflight"]["steps"][0]["run"]
    prefix = "candidates/2026-12-16.0.123.1/"
    for operation, candidate, rollback, release, ok in [
        ("verify", "", "", NOW, True), ("activate", "", "", "", True),
        ("inspect", prefix, "", "", True), ("promote", prefix, "", "", True),
        ("rollback", "", prefix, "", True), ("promote", "", "", "", False),
        ("verify", prefix, "", "", False), ("activate", prefix, "", "", False),
        ("promote", prefix, prefix, "", False), ("promote", prefix, "", NOW, False),
        ("other", "", "", "", False),
    ]:
        env = dict(OPERATION=operation, RELEASE=release, CANDIDATE=candidate, ROLLBACK_FROM=rollback,
                   KEY_ID="id", KEY="key", ENDPOINT="https://fixture.r2.cloudflarestorage.com")
        result = subprocess.run(["bash", "-e", "-c", preflight], env=env)
        assert (result.returncode == 0) == ok, (operation, candidate, rollback, release)
