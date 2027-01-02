"""Replay the address suites against a local V2 index, without using external services."""
import argparse
import hashlib
import json
import urllib.parse
import urllib.request
from collections import Counter, defaultdict
from pathlib import Path

from scripts.proto_score_address import STRICT_VERSION, strict_rank

SUITES = ("address-eval", "written-address", "numbered-street-address", "missing-house-number")


def rank(suite, case, features):
    """Historical score for comparison with previous forward reports."""
    from scripts.benchmark_v2_forward import retained_candidates, score_case
    from scripts.proto_score_numbered import same_address
    from scripts.proto_score_written import right

    if suite in ("written-address", "numbered-street-address"):
        candidates = retained_candidates(case, features, limit=10)
        return next((i for i, item in enumerate(candidates, 1)
                     if (right(case, {"candidates": [item]}) if suite == "written-address"
                         else same_address(case, item))), None)
    # Do not count returning a street as finding a house or vice versa.
    return next((i for i, f in enumerate(features, 1)
                 if f["properties"]["feature_type"] == case["expected_feature_type"]
                 and score_case(case, [f], semantic_scoring=True)[0]), None)


def legacy_features(features):
    """Project the same search hits into the old /v2/forward scoring shape."""
    projected = []
    for feature in features:
        hit = feature["properties"]["geocoding"]
        projected.append({
            "id": feature.get("id"), "geometry": feature["geometry"],
            "properties": {"name": hit.get("name"), "feature_type": hit["layer"]},
        })
    return projected


def cases_for(suite):
    return json.loads(Path(f"benchmarks/{suite}-cases-v1.json").read_text())["cases"]


def target_id(case):
    if case["expected_feature_type"] == "address":
        return case.get("expected_gers_id") or case["id"].rsplit(":", 1)[-1]


def match_targets(db, source, output):
    """Check which frozen address targets still have a numbered street under the same ID."""
    ids = {target_id(case) for suite in SUITES for case in cases_for(suite)}
    ids.discard(None)
    db.execute("CREATE TEMP TABLE targets AS SELECT unnest(?) AS id", [sorted(ids)])
    found = db.execute("""
        SELECT id FROM read_parquet(?) SEMI JOIN targets USING (id)
        WHERE trim(street) <> '' AND trim(number) <> ''
    """, [str(source)]).fetchall()
    output.write_text(json.dumps(sorted(row[0] for row in found)))


def run(url, matched=None, report=None):
    details = {}
    for suite in SUITES:
        cases = cases_for(suite)
        groups = defaultdict(Counter)
        expensive = Counter()
        ranks = []
        strict_ranks = []
        reasons = Counter()
        reads = []
        if report:
            # Only compare by row when the ordered case definitions match.
            digest = hashlib.sha256(json.dumps(cases, sort_keys=True).encode()).hexdigest()
            details[suite] = {"cases_sha256": digest, "strict_version": STRICT_VERSION, "rows": []}
        for case in cases:
            # One local request supplies the public address components and diagnostic read counts.
            params = dict(q=case["query"], limit=10, debug=1)
            if case.get("proximity"):
                params["proximity"] = ",".join(map(str, case["proximity"]))
            params.update(case.get("request_params") or {})
            with urllib.request.urlopen(url + "/v2/search?" + urllib.parse.urlencode(params),
                                        timeout=60) as response:
                data = json.load(response)
            ranks.append(rank(suite, case, legacy_features(data["features"])))
            strict, reason = strict_rank(suite, case, data["features"])
            strict_ranks.append(strict)
            reasons[reason] += 1
            meta = data["debug"]
            storage = {key: value[0] for key, value in meta["storage"].items()}
            reads.append(sum(storage.values()))
            if report:
                details[suite]["rows"].append({
                    "strict_rank": strict, "strict_reason": reason,
                    "rank": ranks[-1], "reads": reads[-1], "rounds": meta["rounds"],
                    "pass_reads": meta["pass_reads"], "storage": meta["storage"],
                    "retained": target_id(case) in matched if matched is not None and target_id(case) else None,
                })
            if reads[-1] >= 100:
                expensive.update(storage)
                if report:
                    # Runner workspaces are disposable. Retain enough to
                    # locate slow cases in the same revision's fixtures.
                    print("READ_TRACE", suite, len(ranks) - 1, json.dumps(details[suite]["rows"][-1]))
            labels = [case["strata"]["country"]]
            if matched is not None and target_id(case):
                labels.append("retained" if target_id(case) in matched else "unmatched")
            for label in labels:
                groups[label].update(n=1, first=int(ranks[-1] == 1), strict_first=int(strict == 1),
                                     high_reads=int(reads[-1] >= 100))
        for label, values in sorted(groups.items()):
            print("GROUP", suite, label, json.dumps(dict(values)))
        print("READS_100_PLUS", suite, json.dumps(dict(expensive)))
        print("STRICT_REASONS", suite, json.dumps(dict(reasons), sort_keys=True))
        reads.sort()
        print(f"CHECK {suite} n={len(ranks)} first={ranks.count(1)} in_ten={sum(map(bool, ranks))} "
              f"reads_p50={reads[len(reads)//2]} reads_p95={reads[int(len(reads)*0.95)]} "
              f"strict_version={STRICT_VERSION} strict_first={strict_ranks.count(1)} "
              f"strict_in_ten={sum(map(bool, strict_ranks))}", flush=True)
    if report:
        report.write_text(json.dumps(details))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url")
    parser.add_argument("matched", nargs="?", type=Path)
    parser.add_argument("--report", type=Path, help="write per-case ranks and read counts in fixture order")
    args = parser.parse_args()
    run(args.url, set(json.loads(args.matched.read_text())) if args.matched else None, args.report)
