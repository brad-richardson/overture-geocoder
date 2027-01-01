"""Compare nearby street and POI completions on the same records before and after tiering.

Run against a local diagnostic server. Supply the same uncompressed, projected
V2 record TSV for both runs, even if the server uses Snappy. No house queries.
"""
import argparse
import hashlib
import heapq
import json
import statistics
import urllib.parse
import urllib.request
from collections import defaultdict
from pathlib import Path


def sample(path, count):
    """Keep a repeatable sample, independent of source order, across score bands."""
    groups = defaultdict(list)
    with path.open("rb") as rows:
        for line in rows:
            fields = line.rstrip(b"\n").split(b"\t")
            if len(fields) < 13 or fields[12] not in (b"street", b"poi"):
                continue
            layer, score = fields[12].decode(), int(fields[7])
            if layer == "street":
                band = "180+" if score >= 180 else "150-179" if score >= 150 else "<150"
            elif score >= 140:
                band = "200+" if score >= 200 else "140-199"
            else:
                continue
            name = fields[1].decode().strip()
            if not 6 <= len(name) <= 80 or not name[0].isalpha():
                continue
            point = (fields[9] + b"," + fields[8]).decode()
            item = (hashlib.sha256(fields[0]).digest(), fields[0].decode().removeprefix("base:"), name, point)
            pool = groups[layer, band]
            if len(pool) < count:
                heapq.heappush(pool, item)
            else:
                heapq.heappushpop(pool, item)
    return groups


def check(url, layer, items, length):
    hits, reads, sizes, rounds = 0, [], [], []
    for _, target, name, point in sorted(items):
        query = urllib.parse.urlencode(dict(q=name[:length], layer=layer, proximity=point, limit=5, debug=1))
        with urllib.request.urlopen(f"{url}/v2/search?{query}", timeout=30) as response:
            body = json.load(response)
        hits += any(f.get("id") == target for f in body["features"])
        cost = body["debug"]
        if body["geocoding"].get("mode") == "suggest" and cost["reads"] > 1:
            raise RuntimeError("suggestion used multiple reads")
        reads.append(cost["reads"])
        sizes.append(cost["bytes"])
        rounds.append(cost["rounds"])
    return dict(n=len(items), top5=hits, reads_median=statistics.median(reads),
                bytes_median=statistics.median(sizes), rounds_median=statistics.median(rounds))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("records", type=Path)
    parser.add_argument("url")
    parser.add_argument("--count", type=int, default=100)
    args = parser.parse_args()
    if args.count < 1:
        parser.error("count must be positive")
    samples = sample(args.records, args.count)
    if not samples:
        parser.error("no eligible records")
    for (layer, band), items in sorted(samples.items()):
        for length in (6, 10):
            result = check(args.url.rstrip("/"), layer, items, length)
            print(layer, band, length, json.dumps(result), flush=True)
