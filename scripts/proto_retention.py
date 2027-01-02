"""Offline review of a complete experimental V2 bucket listing and operator state."""
import argparse
import json
from collections import defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

from scripts.proto_publish import ACTIVE, BUCKET, FILES, GENERATION

COMPLETE = FILES | {"claim.json", "manifest.json", "verified.json"}


def references(state, pointer_listed):
    if state["bucket"] != BUCKET:
        raise ValueError("expected only the experimental V2 bucket")
    refs = defaultdict(set)
    for label in ("deployed", "pending", "rollback", "failed"):
        values = state[label]
        if not isinstance(values, list) or (label == "deployed" and not values):
            raise ValueError(f"confirm {label} prefixes")
        for prefix in values:
            refs[prefix].add(label)
    pointer = state["pointer"]
    if (pointer is not None) != pointer_listed:
        raise ValueError("pointer evidence and listing disagree")
    if pointer is not None:
        if pointer["version"] != 1:
            raise ValueError("unknown pointer version")
        for key in ("prefix", "previous"):
            if pointer[key] is not None:
                refs[pointer[key]].add("active" if key == "prefix" else "previous")
    if any(not GENERATION.fullmatch(prefix) for prefix in refs):
        raise ValueError("expected exact generation prefixes")
    return refs


def plan(listing, state, *, now, hold_days=7):
    """Produce advisory groups only. Never contact storage or enumerate actions."""
    if (listing.get("Name", BUCKET) != BUCKET or listing.get("Prefix") or listing.get("StartAfter")
            or any(listing.get(key) for key in ("IsTruncated", "NextContinuationToken",
                                                "ContinuationToken", "NextToken", "CommonPrefixes"))):
        raise ValueError("expected a complete V2 bucket listing")
    if hold_days < 1:
        raise ValueError("allow at least one day of overlap")
    cutoff = now - timedelta(days=hold_days)
    groups = defaultdict(dict)
    seen = set()
    for obj in listing["Contents"]:
        key, size = obj["Key"], obj["Size"]
        changed = datetime.fromisoformat(obj["LastModified"])
        if key in seen or type(size) is not int or size < 0 or changed.tzinfo is None:
            raise ValueError("duplicate key, invalid size or ambiguous timestamp")
        seen.add(key)
        generation = GENERATION.match(key)
        prefix = generation[0] if generation else None
        groups[prefix][key[len(prefix):] if prefix else key] = (size, changed)
    refs = references(state, ACTIVE in seen)
    for prefix, labels in refs.items():
        if labels & {"deployed", "rollback", "active", "previous"} and set(groups[prefix]) != COMPLETE:
            raise ValueError("missing or ambiguous serving or rollback generation")
    rows = []
    totals = {"hold": 0, "review": 0}
    for prefix, items in sorted(groups.items(), key=lambda pair: pair[0] or ""):
        names = set(items)
        newest = max(changed for _, changed in items.values())
        size = sum(n for n, _ in items.values())
        labels = refs.get(prefix, set())
        protected = labels - {"failed"}
        status = "hold"
        if prefix is None:
            reason = "other roots and unrecognized keys"
        elif protected:
            reason = ", ".join(sorted(protected))
        elif newest > cutoff:
            reason = "recent activity"
        elif names == COMPLETE and not labels:
            status, reason = "review", "unreferenced complete generation"
        elif (labels == {"failed"} and "claim.json" in names and names < COMPLETE
              and "verified.json" not in names
              and ("manifest.json" not in names or FILES <= names)):
            status, reason = "review", "confirmed failed upload or verification"
        else:
            reason = "ambiguous contents or run status"
        totals[status] += size
        rows.append(dict(prefix=prefix, status=status, reason=reason, objects=len(names),
                         bytes=size, newest=newest.isoformat()))
    return dict(bucket=BUCKET, cutoff=cutoff.isoformat(), bytes=totals, groups=rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inventory", type=Path, help="complete list-objects-v2 JSON")
    parser.add_argument("state", type=Path, help="confirmed deployment and build references")
    parser.add_argument("--hold-days", type=int, default=7)
    args = parser.parse_args()
    try:
        report = plan(json.loads(args.inventory.read_text()), json.loads(args.state.read_text()),
                      now=datetime.now(timezone.utc), hold_days=args.hold_days)
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.error(f"cannot classify inventory: {error}")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
