#!/usr/bin/env python3
"""PROTOTYPE: the one-release rule of the v2 monthly build.

v1's id index and every theme of v2's index must come from one Overture
release (docs/plans/2026-12-24-v2-reverse-id-build-sizing.md, section 5): v2
answers `/v2/id/` from v1's id index, and an id of another release is not
there. This script runs before anything is fetched and stops the build if
the rule cannot hold:

* the release to build is the one v1 serves (`overture_release` of v1's
  `/health`), unless `--release` names one, which must then be the same;
* every part the build reads must exist under that release in the public
  bucket (Overture keeps about two releases there).

On success it writes the manifest the index carries (`--manifest`) and
prints the release. It reads public URLs only and writes nothing remote.

Usage:
  python scripts/proto_release_check.py --manifest release-manifest.json
"""
from __future__ import annotations

import argparse
import json
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

V1_HEALTH = "https://geocoder.bradr.dev/health"
BUCKET = "https://overturemaps-us-west-2.s3.amazonaws.com"
RELEASE = re.compile(r"^\d{4}-\d{2}-\d{2}\.\d+$")
# Every part the build reads (scripts/proto_fetch_area.py and
# scripts/proto_fetch_base.py).
PARTS = (
    "theme=places/type=place",
    "theme=addresses/type=address",
    "theme=transportation/type=segment",
    "theme=divisions/type=division",
    "theme=divisions/type=division_area",
    "theme=buildings/type=building",
    "theme=base/type=water",
    "theme=base/type=land",
    "theme=base/type=land_use",
    "theme=base/type=infrastructure",
)


def problems(asked: str | None, v1_release: str | None, inputs: dict[str, str | None]) -> list[str]:
    """Why the build must stop; empty if it may go on.

    `asked` is the release named by hand (or None), `v1_release` what v1's
    id index was built from, `inputs` the release each part would be read
    from (None: that part is not in the public bucket under the release).
    """
    found: list[str] = []
    if v1_release is None or not RELEASE.fullmatch(v1_release):
        return [f"v1 does not say which Overture release it serves (got {v1_release!r})"]
    if asked is not None and asked != v1_release:
        found.append(
            f"release {asked} was asked for, but v1's id index is built from {v1_release}: "
            "run v1's monthly build for that release first, or build v2 from v1's release"
        )
        return found
    for part, release in sorted(inputs.items()):
        if release is None:
            found.append(f"{part} is not in the public bucket under release {asked or v1_release}")
        elif release != v1_release:
            found.append(f"{part} would be read from {release}, v1's id index is from {v1_release}")
    return found


def fetch(url: str) -> bytes:
    last: Exception | None = None
    for attempt in range(3):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "proto-release-check"})
            with urllib.request.urlopen(request, timeout=30) as response:
                return response.read()
        except Exception as error:  # noqa: BLE001 - retried, then reported
            last = error
            time.sleep(5 * (attempt + 1))
    raise RuntimeError(f"{url}: {last}")


def part_exists(release: str, part: str) -> bool:
    prefix = urllib.parse.quote(f"release/{release}/{part}/", safe="")
    listing = fetch(f"{BUCKET}/?list-type=2&max-keys=1&prefix={prefix}")
    return b"<Key>" in listing


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--release", default="", help="empty: the release v1 serves")
    parser.add_argument("--v1-health", default=V1_HEALTH)
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    asked = args.release.strip() or None
    if asked is not None and not RELEASE.fullmatch(asked):
        print(f"error: {asked!r} is not a release id (YYYY-MM-DD.N)", file=sys.stderr)
        return 2
    health = json.loads(fetch(args.v1_health))
    v1_release = health.get("overture_release")
    release = asked or v1_release
    inputs: dict[str, str | None] = {}
    if release and RELEASE.fullmatch(release):
        inputs = {part: (release if part_exists(release, part) else None) for part in PARTS}
    found = problems(asked, v1_release, inputs)
    if found:
        for line in found:
            print(f"error: {line}", file=sys.stderr)
        print("error: the one-release rule does not hold; nothing was fetched or built",
              file=sys.stderr)
        return 1
    args.manifest.write_text(json.dumps({
        "overture_release": release,
        "inputs": inputs,
        "v1_id_index": {"overture_release": v1_release, "version": health.get("version")},
        "checked_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }, indent=2) + "\n")
    print(release)
    return 0


if __name__ == "__main__":
    sys.exit(main())
