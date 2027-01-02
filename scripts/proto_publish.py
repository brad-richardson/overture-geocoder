"""Stage, verify and switch immutable world indexes in the experimental bucket.

The world trial only calls inventory() and verify_files() on disposable files.
No operation here removes a generation. The active pointer is the only mutable key.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import uuid
from pathlib import Path

from scripts.proto_world_trial import HERE, local_server

BUCKET = "geocoder-v2-proto"
ACTIVE = "candidates/active-v1.json"
# Match the Worker reader's four components and 96-character name bound.
GENERATION = re.compile(r"candidates/(?=[^/]{1,96}/)([0-9]{4}-[0-9]{2}-[0-9]{2}\.[0-9]+)\.[0-9]+\.[0-9]+/")
FILES = frozenset("""
    meta.json postings.bin records.bin records.idx cells.idx areas.bin areas.idx areas.bloom
    fuzzy.bin fuzzy.idx locality.bin locality.idx pointers.bin pointers.idx common.terms
    skips.bin names.bin names.idx numbers.bin terms.dict terms.idx terms-inline.dict terms-inline.idx
    reverse-blocks.bin reverse-blocks.idx reverse-points.bin reverse-points.idx
    suggest.bin suggest.idx address-grid-v1.bin
""".split())


def generation(release, run, attempt):
    value = f"candidates/{release}.{run}.{attempt}/"
    if not GENERATION.fullmatch(value):
        raise ValueError("invalid V2 generation")
    return value


def encode(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()


def digest(obj):
    return hashlib.sha256(encode(obj)).hexdigest()


def checksum(path):
    with path.open("rb") as src:
        return {"bytes": path.stat().st_size, "sha256": hashlib.file_digest(src, "sha256").hexdigest()}


def inventory(index, release, run, attempt):
    prefix = generation(release, run, attempt)
    if {p.name for p in index.iterdir()} != FILES:
        raise ValueError(f"unexpected or missing index files: {sorted(FILES ^ {p.name for p in index.iterdir()})}")
    meta = json.loads((index / "meta.json").read_bytes())
    if (meta["schema"] != "geocoder-proto-split-v1" or meta["suggestions"] != "prefix-v1"
            or meta["address_grid"] != "address-grid-v1.bin" or not meta["records"]):
        raise ValueError("incomplete split index")
    entries = {}
    for name in sorted(FILES):
        path = index / name
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"invalid file {name}")
        entries[name] = checksum(path)
        print(f"FILE {name} bytes={entries[name]['bytes']}", flush=True)
    return dict(prefix=prefix, release=release, revision=os.getenv("GITHUB_SHA", "local"),
                records=meta["records"], files=entries)


def verify_files(index, manifest):
    if set(manifest["files"]) != FILES:
        raise ValueError("incomplete file list")
    for name in sorted(FILES):
        if checksum(index / name) != manifest["files"][name]:
            raise ValueError(f"checksum mismatch for {name}")
    print(f"CHECK verified_files={len(FILES)} prefix={manifest['prefix']}", flush=True)


def client():
    import boto3
    from botocore.config import Config

    endpoint = os.environ["AWS_ENDPOINT_URL"]
    if not re.fullmatch(r"https://[a-zA-Z0-9]+\.r2\.cloudflarestorage\.com", endpoint):
        raise ValueError("expected the account R2 endpoint")
    return boto3.client("s3", endpoint_url=endpoint, region_name="auto", config=Config(
        retries={"max_attempts": 8, "mode": "standard"}, request_checksum_calculation="when_required",
        response_checksum_validation="when_required"))


def put(store, key, value, previous=None):
    condition = {"IfMatch": previous} if previous else {"IfNoneMatch": "*"}
    store.put_object(Bucket=BUCKET, Key=key, Body=encode(value), ContentType="application/json", **condition)


def read(store, key):
    result = store.get_object(Bucket=BUCKET, Key=key)
    return json.loads(result["Body"].read()), result["ETag"]


def current(store):
    try:
        pointer, etag = read(store, ACTIVE)
    except store.exceptions.NoSuchKey:
        return {"prefix": None}, None
    if pointer.get("version") != 1 or "prefix" not in pointer:
        raise ValueError("invalid active pointer")
    if pointer["prefix"] is not None and not GENERATION.fullmatch(pointer["prefix"]):
        raise ValueError("invalid active prefix")
    return pointer, etag


def stage(store, index, manifest):
    prefix = manifest["prefix"]
    if not GENERATION.fullmatch(prefix) or set(manifest["files"]) != FILES:
        raise ValueError("invalid candidate")
    _, base = current(store)
    # The create-only claim also fences concurrent writers. A failed run
    # leaves an unservable prefix. A retry always gets a new attempt number.
    if store.list_objects_v2(Bucket=BUCKET, Prefix=prefix, MaxKeys=1)["KeyCount"]:
        raise ValueError("generation already in use")
    put(store, prefix + "claim.json", {"base": base})
    for name in sorted(FILES):
        started = time.monotonic()
        store.upload_file(str(index / name), BUCKET, prefix + name)
        print(f"UPLOAD {name} seconds={time.monotonic()-started:.1f}", flush=True)
    put(store, prefix + "manifest.json", manifest)
    print(f"CHECK staged={prefix}", flush=True)


def release_of(prefix):
    match = GENERATION.fullmatch(prefix)
    if not match:
        raise ValueError("invalid candidate prefix")
    return match[1]


def candidate(store, prefix):
    release = release_of(prefix)
    manifest, _ = read(store, prefix + "manifest.json")
    if (manifest["prefix"] != prefix or set(manifest["files"]) != FILES
            or manifest["release"] != release):
        raise ValueError("manifest does not match candidate")
    return manifest


def snapshot(store, manifest, claim):
    """Bind the verified bytes to their object versions and the staged pointer."""
    versions = {}
    for name in sorted(FILES):
        head = store.head_object(Bucket=BUCKET, Key=manifest["prefix"] + name)
        if head["ContentLength"] != manifest["files"][name]["bytes"] or not head["ETag"]:
            raise ValueError(f"invalid staged object {name}")
        # Opaque change detector only. A multipart ETag is not a file checksum.
        versions[name] = head["ETag"]
    return digest([manifest, claim, versions])


def canary(index):
    from scripts.proto_integrated import public_checks
    from scripts.proto_regressions import run as regressions

    with local_server(index) as url:
        public_checks(url)
        if regressions(url):
            raise ValueError("world index failed public V2 regressions")
        subprocess.run([sys.executable, HERE / "proto_trial_checks.py", url], check=True)


def verify(store, prefix, index):
    manifest = candidate(store, prefix)
    claim, _ = read(store, prefix + "claim.json")
    before = snapshot(store, manifest, claim)
    index.mkdir(parents=True, exist_ok=False)
    for name in sorted(FILES):
        started = time.monotonic()
        store.download_file(BUCKET, prefix + name, str(index / name))
        print(f"DOWNLOAD {name} seconds={time.monotonic()-started:.1f}", flush=True)
    verify_files(index, manifest)
    canary(index)
    if before != snapshot(store, manifest, claim):
        raise ValueError("objects changed during verification")
    put(store, prefix + "verified.json", {"sha256": digest(manifest), "snapshot": before})


def verified(store, prefix, etag, *, rollback=False):
    """Read-only checks, shared by inspection and the approved switch."""
    release_of(prefix)
    claim, _ = read(store, prefix + "claim.json")
    if set(claim) != {"base"}:
        raise ValueError("invalid candidate claim")
    if not rollback and claim["base"] != etag:
        raise ValueError("active index changed since staging")
    manifest = candidate(store, prefix)
    receipt, _ = read(store, prefix + "verified.json")
    if receipt["sha256"] != digest(manifest):
        raise ValueError("candidate has not passed verification")
    state = snapshot(store, manifest, claim)
    legacy = set(receipt) == {"sha256"}
    if not legacy and receipt.get("snapshot") != state:
        raise ValueError("candidate changed after verification")
    return manifest, state, legacy


def inspect(store, prefix):
    """Read-only evidence before approval, including pre-snapshot generations."""
    active, etag = current(store)
    manifest, state, legacy = verified(store, prefix, etag)
    if legacy:
        # Earlier receipts lack object versions. Stream one file at a time
        # without another world build, local index copy or receipt write.
        for name in sorted(FILES):
            print(f"VERIFY {name}", file=sys.stderr, flush=True)
            body = store.get_object(Bucket=BUCKET, Key=prefix + name)["Body"]
            checksum = hashlib.sha256()
            try:
                while chunk := body.read(8 << 20):
                    checksum.update(chunk)
            finally:
                body.close()
            if checksum.hexdigest() != manifest["files"][name]["sha256"]:
                raise ValueError(f"checksum mismatch for {name}")
        _, after, _ = verified(store, prefix, current(store)[1])
        if after != state:
            raise ValueError("candidate changed during inspection")
    return state, dict(prefix=prefix, revision=manifest["revision"], active=active["prefix"],
                       manifest_sha256=digest(manifest), snapshot=state, streamed=legacy)


def switch(store, prefix, rollback=False, *, expected=None):
    release_of(prefix)
    active, etag = current(store)
    if rollback:
        # Require the operator's observed generation, even on a delayed retry.
        if active["prefix"] != prefix or "previous" not in active:
            raise ValueError("rollback source has changed")
        prefix = active["previous"]
        expected = active.get("previous_snapshot")
    state = None
    if prefix is not None:
        _, state, legacy = verified(store, prefix, etag, rollback=rollback)
        if expected is not None and expected != state:
            raise ValueError("candidate changed since inspection")
        if legacy and expected is None:
            raise ValueError("older receipt lacks an inspected snapshot")
    # Preserve the inspected versions for rollback, even for older receipts.
    # A fresh ID avoids reusing an earlier ETag after a rollback.
    pointer = dict(version=1, change=uuid.uuid4().hex, prefix=prefix, previous=active["prefix"],
                   snapshot=state, previous_snapshot=active.get("snapshot"))
    put(store, ACTIVE, pointer, etag)
    print("SWITCH", json.dumps(pointer), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["stage", "verify", "inspect", "promote", "activate", "rollback"])
    parser.add_argument("--snapshot")
    parser.add_argument("--index", type=Path)
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--prefix", required=True)
    args = parser.parse_args()
    if (args.operation == "promote") != (args.snapshot is not None):
        parser.error("only promote takes a required --snapshot")
    if args.operation in ("activate", "inspect", "promote"):
        from scripts.proto_release_check import V1_HEALTH, fetch

        release = release_of(args.prefix)
        health = json.loads(fetch(V1_HEALTH))
        if health.get("status") != "ok" or health.get("overture_release") != release:
            raise ValueError("V1 is unhealthy or its release differs from the candidate")
    store = client()
    if args.operation == "stage":
        manifest = json.loads(args.manifest.read_bytes())
        if args.prefix != manifest["prefix"] or manifest["revision"] != os.environ["GITHUB_SHA"]:
            raise ValueError("wrong candidate or checkout")
        stage(store, args.index, manifest)
    elif args.operation == "verify":
        verify(store, args.prefix, args.index)
    elif args.operation == "inspect":
        state, report = inspect(store, args.prefix)
        print(encode(report).decode())
        if "GITHUB_OUTPUT" in os.environ:
            with open(os.environ["GITHUB_OUTPUT"], "a") as out:
                print(f"snapshot={state}", file=out)
    else:
        switch(store, args.prefix, rollback=args.operation == "rollback", expected=args.snapshot)


if __name__ == "__main__":
    main()
