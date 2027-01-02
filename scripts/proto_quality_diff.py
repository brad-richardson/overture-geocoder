"""Compare ordered frozen suites from two V2 forward-report.json artifacts."""

import argparse
import json
from pathlib import Path


def stats(rows, key):
    return {"first": sum(r[key] == 1 for r in rows), "ten": sum(0 < (r[key] or 0) <= 10 for r in rows)}


def costs(rows):
    reads = sorted(r["reads"] for r in rows)
    return {"total": sum(reads), "p95": reads[int(0.95 * len(reads))], "expensive": sum(r >= 100 for r in reads)}


def changes(before, after, key):
    result = {"before": stats(before, key), "after": stats(after, key)}
    for label, cutoff in (("first", 1), ("ten", 10)):
        gains, losses = [], []
        for i, (a, b) in enumerate(zip(before, after, strict=True)):
            hit_a = 0 < (a[key] or 0) <= cutoff
            hit_b = 0 < (b[key] or 0) <= cutoff
            if hit_a != hit_b:
                (gains if hit_b else losses).append(i)
        result[label] = {
            "gains": gains,
            "losses": losses,
            "retained_losses": [i for i in losses if before[i].get("retained") and after[i].get("retained")],
        }
    return result


def compare(previous, current):
    report = {}
    for name in sorted(previous.keys() | current.keys()):
        old, new = previous.get(name, {}), current.get(name, {})
        before, after = old.get("rows", []), new.get("rows", [])
        if (
            not before
            or len(before) != len(after)
            or not old.get("cases_sha256")
            or old["cases_sha256"] != new.get("cases_sha256")
        ):
            report[name] = {"skipped": "Missing or changed fixtures"}
            continue
        deltas = [(b["reads"] - a["reads"], i) for i, (a, b) in enumerate(zip(before, after))]
        suite = report[name] = {
            "n": len(after),
            "rank": changes(before, after, "rank"),
            "reads": {
                "before": costs(before),
                "after": costs(after),
                "new_expensive": [i for _, i in deltas if before[i]["reads"] < 100 <= after[i]["reads"]],
                "largest_increases": [
                    {"case": i, "extra": d} for d, i in sorted(deltas, reverse=True)[:5] if d > 0
                ],
            },
        }
        if new.get("strict_version") and old.get("strict_version") == new["strict_version"]:
            suite["strict_version"] = new["strict_version"]
            suite["strict_rank"] = changes(before, after, "strict_rank")
    return report


def summary(report):
    for name, suite in report.items():
        if "skipped" in suite:
            print(f"- {name} skipped ({suite['skipped']})")
            continue
        print(f"#### {name} ({suite['n']})")
        for key in ("rank", "strict_rank"):
            if key not in suite:
                print("- No comparable strict score in the baseline.")
                continue
            data = suite[key]
            for metric in ("first", "ten"):
                diff = data[metric]
                print(
                    f"- {key} top {1 if metric == 'first' else 10} "
                    f"{data['before'][metric]} → {data['after'][metric]} "
                    f"(+{len(diff['gains'])}, −{len(diff['losses'])}, "
                    f"{len(diff['retained_losses'])} losses with IDs in both sources)"
                )
        reads = suite["reads"]
        print(
            f"- Logical reads {reads['before']['total']} → {reads['after']['total']}, "
            f"p95 {reads['before']['p95']} → {reads['after']['p95']}, "
            f"{len(reads['new_expensive'])} new cases at 100+ reads. "
            "See quality-diff.json for zero-based case numbers."
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    report = compare(json.loads(args.previous.read_text()), json.loads(args.current.read_text()))
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    summary(report)
