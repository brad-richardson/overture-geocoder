"""Structural contract tests for the R2 rebuild/patch/retention workflows.

These parse the workflow YAML and assert *structural* invariants (needs-graph,
concurrency, matrices, step ordering, which jobs may write the root catalog)
rather than matching raw workflow text, so they do not go vacuous when step
names or wording drift.

Note: PyYAML parses the ``on:`` trigger key as the boolean ``True`` (YAML 1.1),
so a workflow's triggers live under ``wf[True]`` — none of the checks below need
them, but keep it in mind before adding trigger assertions.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
REBUILD = WORKFLOWS / "rebuild-r2-shards.yml"
RETAIN = WORKFLOWS / "retain-one-v1-copy.yml"
PATCH = WORKFLOWS / "patch-id-stage.yml"
STAC_SOURCES = sorted(
    (ROOT / "crates" / "geocoder-worker" / "src").glob("stac*/**/*.rs")
) + [ROOT / "crates" / "geocoder-worker" / "src" / "stac.rs"]

# The 3-hex-prefix build fan-out is split into these four ranges everywhere the
# ID pipeline references them (rebuild staging + build, patch build + marker
# invalidation). All definitions must agree with this canonical set.
CANONICAL_RANGES = {("000", "3ff"), ("400", "7ff"), ("800", "bff"), ("c00", "fff")}


def load(path):
    return yaml.safe_load(path.read_text())


def jobs(wf):
    return wf["jobs"]


def step_by_name(job, name):
    for step in job.get("steps", []):
        if step.get("name") == name:
            return step
    raise AssertionError(f"step {name!r} not found; have {step_names(job)}")


def step_names(job):
    return [s.get("name") for s in job.get("steps", [])]


def _join_continuations(script):
    # Collapse `\<newline>  ` shell line-continuations so a command and its
    # arguments live on one logical line for matching.
    return re.sub(r"\\\n\s*", " ", script)


# The root discovery catalog is written two ways now, both owned by the
# finalize jobs:
#   1. `aws s3 cp <source> "s3://geocoder-shards/catalog.json"` — the rebuild
#      retention prune's publish.
#   2. the tested Python `finalize_rebuild.py promote|recover` paths, which own
#      the compare-before-swap publish, rollback, and crash-window restore.
# Reads go through scripts/r2_catalog_fetch.sh and never name the literal, and
# backups target `.../backups/catalog-*.json`, so these patterns match
# root-catalog writers exclusively.
CATALOG_WRITE = re.compile(r'aws s3 cp\s+\S+\s+"s3://geocoder-shards/catalog\.json"')
CATALOG_WRITE_PY = re.compile(r"finalize_rebuild\.py\s+(?:promote|recover)\b")


def _writes_root_catalog(job):
    for step in job.get("steps", []):
        run = step.get("run")
        if not run:
            continue
        joined = _join_continuations(run)
        if CATALOG_WRITE.search(joined) or CATALOG_WRITE_PY.search(joined):
            return True
    return False


def _ranges_from_include(job):
    include = job["strategy"]["matrix"]["include"]
    return {(str(e["prefix_start"]), str(e["prefix_end"])) for e in include}


def _ranges_from_extra_args(job):
    ranges = set()
    for entry in job["strategy"]["matrix"]["include"]:
        m = re.search(r"--prefix-start\s+(\w+)\s+--prefix-end\s+(\w+)", entry["extra_args"])
        assert m, f"no prefix range in {entry!r}"
        ranges.add((m.group(1), m.group(2)))
    return ranges


def _ranges_from_for_loop(script):
    m = re.search(r"for RANGE in ([0-9a-f\- ]+?)\s*;?\s*(?:\n|do)", script)
    assert m, "no `for RANGE in ...` loop found"
    return {tuple(tok.split("-")) for tok in m.group(1).split()}


def _stac_const(name):
    text = "\n".join(p.read_text() for p in STAC_SOURCES if p.exists())
    # Rust numeric literals may carry underscore separators (e.g. 60_000).
    m = re.search(rf"{name}[^=]*=\s*(\d[\d_]*)", text)
    assert m, f"{name} not found in the worker stac module"
    return int(m.group(1).replace("_", ""))


# --- (a) only the finalize jobs may write the root catalog -------------------


def test_only_finalize_jobs_write_the_root_catalog():
    writers = {name for name, job in jobs(load(REBUILD)).items() if _writes_root_catalog(job)}
    assert writers == {"finalize-release", "post-finalize"}, writers


# --- (b) finalize-release needs-graph and completeness gate ------------------


def test_finalize_release_needs_graph_and_completeness_gate():
    finalize = jobs(load(REBUILD))["finalize-release"]
    assert finalize["needs"] == ["prep", "rebuild-shards", "id-post"]
    gate = " ".join(finalize["if"].split())
    assert "needs.rebuild-shards.result == 'success'" in gate
    assert "needs.id-post.result == 'success'" in gate
    assert "needs.prep.outputs.complete == 'true'" in gate


# --- (b2) finalize-only dispatch mode -----------------------------------------


def _rebuild_dispatch_inputs():
    wf = load(REBUILD)
    triggers = wf[True] if True in wf else wf["on"]
    return triggers["workflow_dispatch"]["inputs"]


def test_finalize_only_input_is_an_opt_in_boolean():
    finalize_only = _rebuild_dispatch_inputs()["finalize_only"]
    assert finalize_only["type"] == "boolean"
    assert finalize_only["default"] is False


def test_finalize_only_skips_every_build_job():
    rebuild = jobs(load(REBUILD))
    guard = "needs.prep.outputs.finalize_only != 'true'"
    # The three root build jobs carry the guard directly; every other id-* job
    # keeps the default success() condition, so a skipped need cascades the
    # skip down the whole ID chain without per-job guards.
    for name in ("rebuild-shards", "id-stage-registry", "id-stage-release"):
        assert guard in " ".join(rebuild[name]["if"].split()), name
    for name in ("id-stage-release-finalize", "id-dictionary", "id-build", "id-post"):
        assert "if" not in rebuild[name], name


def test_finalize_release_gate_covers_both_modes():
    gate = " ".join(jobs(load(REBUILD))["finalize-release"]["if"].split())
    # always() is what lets the job evaluate its branch at all when its needs
    # were skipped (the default success() would cascade the skip).
    assert gate.startswith("always()")
    # finalize-only mode requires both build families to have been SKIPPED by
    # their guards, never failed; normal mode still requires both successes
    # (asserted in the completeness-gate test above).
    assert "needs.prep.outputs.finalize_only == 'true'" in gate
    assert "needs.rebuild-shards.result == 'skipped'" in gate
    assert "needs.id-post.result == 'skipped'" in gate


def test_prep_validates_finalize_only_dispatch_shape():
    prep = jobs(load(REBUILD))["prep"]
    mode = step_by_name(prep, "Validate build and promotion mode")["run"]
    for fragment in (
        "finalize_only requires an explicit version input",
        "finalize_only requires promote=true",
        "finalize_only requires a complete-build dispatch",
    ):
        assert fragment in mode, fragment
    # The version step flips the prefix-existence check by mode: finalize-only
    # requires a non-empty existing prefix, normal runs still reject one.
    version = step_by_name(prep, "Compute version")["run"]
    assert "finalize_only requires existing objects" in version
    assert "already exists in R2; choose a new version" in version


def test_promote_and_recover_run_python_unbuffered():
    rebuild = jobs(load(REBUILD))
    promote = step_by_name(
        rebuild["finalize-release"], "Atomically promote and smoke production"
    )["run"]
    assert re.search(
        r"python3? -u scripts/finalize_rebuild\.py promote",
        _join_continuations(promote),
    )
    recover = step_by_name(
        rebuild["post-finalize"], "Recover an interrupted catalog promotion"
    )["run"]
    assert re.search(
        r"python3? -u scripts/finalize_rebuild\.py recover",
        _join_continuations(recover),
    )


# --- (c) one shared production-catalog concurrency group ----------------------


def test_all_catalog_writers_share_one_concurrency_group():
    for path in (REBUILD, RETAIN, PATCH):
        assert load(path)["concurrency"]["group"] == "r2-production-catalog", path.name


# --- (d) hex-range matrices are identical everywhere -------------------------


def test_hex_range_matrices_are_identical_everywhere():
    rebuild = jobs(load(REBUILD))
    patch = jobs(load(PATCH))
    sources = {
        "rebuild id-build": _ranges_from_include(rebuild["id-build"]),
        "rebuild id-stage-registry": _ranges_from_extra_args(rebuild["id-stage-registry"]),
        "patch build-ranges": _ranges_from_include(patch["build-ranges"]),
        "patch force-rebuild loop": _ranges_from_for_loop(
            step_by_name(
                patch["patch-stage"], "Force complete rebuilds of affected ranges"
            )["run"]
        ),
    }
    for label, ranges in sources.items():
        assert ranges == CANONICAL_RANGES, f"{label}: {ranges}"


def test_rebuild_prune_waits_between_catalog_publish_and_delete():
    prune = step_by_name(
        jobs(load(REBUILD))["post-finalize"],
        "Prune only after successful promotion and smoke",
    )["run"]
    publish = prune.index('"s3://geocoder-shards/catalog.json"')
    wait = re.search(r"sleep\s+\d+", prune)
    delete = prune.index("aws s3 rm")
    assert wait is not None, "no sleep in prune step"
    assert publish < wait.start() < delete


# --- item-1 coupling: retention floor + TTL wait track worker constants ------


def test_retention_and_ttl_track_worker_constants():
    fallback = _stac_const("MAX_VERSION_ATTEMPTS")  # 4
    cache_ttl = _stac_const("CATALOG_CACHE_TTL")  # 300
    # Worst-case catalog staleness stacks the edge-cache TTL with the
    # in-isolate text memo: a memo entry written at the last instant of the
    # cache TTL can serve the pre-prune catalog for another TEXT_MEMO_TTL_MS.
    text_memo_s = _stac_const("TEXT_MEMO_TTL_MS") // 1000  # 60
    worst_case_staleness = cache_ttl + text_memo_s  # 360

    prune = step_by_name(
        jobs(load(REBUILD))["post-finalize"],
        "Prune only after successful promotion and smoke",
    )["run"]
    keep = re.search(r"KEEP_VERSIONS=(\d+)", prune)
    assert keep and int(keep.group(1)) == fallback

    sleeps = [int(s) for s in re.findall(r"sleep\s+(\d+)", prune)]
    assert sleeps and max(sleeps) >= worst_case_staleness, sleeps


# --- behavioral: the jq guard patch-id-stage uses to reject a live version ---


def test_patch_rejects_catalogued_version_via_jq_guard():
    reject = step_by_name(
        jobs(load(PATCH))["patch-stage"], "Reject immutable finalized releases"
    )["run"]
    assert "any(.links[]?;" in reject  # the guard the jq below exercises

    catalog = {
        "links": [
            {"rel": "child", "href": "./2026-07-13.0/collection.json"},
            {"rel": "child", "href": "./2026-06-01.0/collection.json"},
        ]
    }
    result = subprocess.run(
        [
            "jq", "-e", "--arg", "version", "2026-07-13.0",
            'any(.links[]?; .rel == "child" and '
            '((.href | ltrimstr("./") | split("/")[0]) == $version))',
        ],
        input=json.dumps(catalog),
        text=True,
        capture_output=True,
    )
    assert result.returncode == 0
