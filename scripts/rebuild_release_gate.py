#!/usr/bin/env python3
"""Decide whether a scheduled v1 rebuild has a new Overture release to build.

The monthly schedule runs on the 25th. If Overture has not published since the
serving build, rebuilding would publish a byte-for-byte duplicate generation
under a new version and start another retention cycle for nothing.

The serving build's Overture release is read from ``{version}/id-meta.json``,
which finalize requires to carry ``overture_release``. Every check fails open:
if anything about the current build cannot be read, the rebuild proceeds, so a
broken gate can delay nothing.

    rebuild_release_gate.py current-version CATALOG
        Print the catalog's latest child version (exit 1 if none).
    rebuild_release_gate.py decide --latest-release R [--id-meta PATH]
        Print ``build=true|false`` (GITHUB_OUTPUT format) and log why.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def current_version(catalog: dict) -> str | None:
    for link in catalog.get("links", []):
        if isinstance(link, dict) and link.get("rel") == "child" and link.get("latest"):
            href = link.get("href")
            if isinstance(href, str) and href.strip("./"):
                return href.strip("./").split("/")[0]
    return None


def decide(latest_release: str, id_meta: dict | None) -> tuple[bool, str]:
    if not latest_release:
        return True, "latest Overture release unknown; building"
    if id_meta is None:
        return True, "serving build's id-meta.json unreadable; building"
    serving = id_meta.get("overture_release")
    if not isinstance(serving, str) or not serving:
        return True, "serving build records no overture_release; building"
    if serving == latest_release:
        return False, f"serving build already uses Overture {serving}; skipping"
    return True, f"Overture {latest_release} is newer than serving {serving}; building"


def _load(path: str | None) -> dict | None:
    if not path:
        return None
    try:
        value = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None
    return value if isinstance(value, dict) else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    cur = sub.add_parser("current-version")
    cur.add_argument("catalog")
    dec = sub.add_parser("decide")
    dec.add_argument("--latest-release", default="")
    dec.add_argument("--id-meta")
    args = parser.parse_args(argv)

    if args.command == "current-version":
        version = current_version(_load(args.catalog) or {})
        if version is None:
            print("catalog has no latest child", file=sys.stderr)
            return 1
        print(version)
        return 0

    build, reason = decide(args.latest_release.strip(), _load(args.id_meta))
    print(reason, file=sys.stderr)
    print(f"build={'true' if build else 'false'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
