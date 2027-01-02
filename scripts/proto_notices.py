"""Collect three reviewed V2 place-data license and notice files for inclusion with a distribution."""

import argparse
from datetime import datetime, timezone
import hashlib
from html.parser import HTMLParser
from http.client import HTTPException
import json
from pathlib import Path
from urllib.request import urlopen

# Re-review a changed notice against the publisher before updating its digest.
SOURCES = {
    "NOTICE.txt": (
        "https://opensource.foursquare.com/places-notice-txt/",
        "f6c11432c5fade35f72acec5786d51c48dcc9cc79074dbc4aa3c0f4ff05ddeb5",
    ),
    "Apache-2.0.txt": (
        "https://www.apache.org/licenses/LICENSE-2.0.txt",
        "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
    ),
    "CDLA-Permissive-2.0.txt": (
        "https://raw.githubusercontent.com/Community-Data-License-Agreements/Releases/main/CDLA-Permissive-2.0.txt",
        "4531a67d443284d93ffed0803df5b10634aff21c3d77e381f2d48af01d875868",
    ),
}


class Notice(HTMLParser):
    """Extract the complete visible Foursquare article, including link targets."""

    def __init__(self):
        super().__init__()
        self.inside = False
        self.parts = []
        self.paragraph = False
        self.link = None

    def handle_starttag(self, tag, attrs):
        if tag == "article":
            self.inside = True
        if self.inside and tag in ("p", "h2"):
            self.paragraph = True
        if self.paragraph and tag == "a":
            self.link = dict(attrs).get("href")
        if self.paragraph and tag == "br":
            self.parts.append("\n")

    def handle_endtag(self, tag):
        if tag == "article":
            self.inside = False
        if self.inside and tag == "a" and self.link:
            if not self.parts or self.parts[-1] != self.link:
                self.parts.append(f" ({self.link})")
            self.link = None
        if self.inside and tag in ("p", "h2"):
            self.paragraph = False
            self.parts.append("\n\n")

    def handle_data(self, data):
        if self.paragraph and data.strip():
            self.parts.append(data)


def notice_text(html):
    parser = Notice()
    parser.feed(html.decode("utf-8"))
    parser.close()
    return ("".join(parser.parts).strip() + "\n").encode("utf-8")


def download(url):
    with urlopen(url, timeout=30) as response:
        return response.read(1_000_000)


def collect(folder, fetch=download):
    payloads = {}
    manifest = {"retrieved_utc": datetime.now(timezone.utc).isoformat(), "files": {}}
    for name, (url, expected) in SOURCES.items():
        raw = fetch(url)
        if len(raw) >= 1_000_000:
            raise ValueError(f"oversize response for {name}")
        data = notice_text(raw) if name == "NOTICE.txt" else raw
        digest = hashlib.sha256(data).hexdigest()
        if digest != expected:
            raise ValueError(f"review changed contents of {name} at {url}")
        payloads[name] = data
        manifest["files"][name] = {"url": url, "sha256": digest}
    folder.mkdir()
    for name, data in payloads.items():
        (folder / name).write_bytes(data)
    (folder / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for reviewed notice files")
    args = parser.parse_args()
    try:
        collect(args.output)
    except (ValueError, OSError, HTTPException) as error:
        parser.error(str(error))
