"""Fault injection for the V2-only release protocol. No account or network."""
import io
import json
import sys
from pathlib import Path

import pytest

from scripts import proto_publish as publish, proto_release_check


class Store:
    class exceptions:
        class NoSuchKey(Exception):
            pass

    def __init__(self):
        self.objects = {}
        self.data_reads = []

    def get_object(self, Bucket, Key):
        assert Bucket == publish.BUCKET
        if Key not in self.objects:
            raise self.exceptions.NoSuchKey()
        if Key.split("/")[-1] in publish.FILES:
            self.data_reads.append(Key)
        return {"Body": io.BytesIO(self.objects[Key]), "ETag": str(hash(self.objects[Key]))}

    def head_object(self, Bucket, Key):
        assert Bucket == publish.BUCKET
        if Key not in self.objects:
            raise self.exceptions.NoSuchKey()
        return {"ContentLength": len(self.objects[Key]), "ETag": str(hash(self.objects[Key]))}

    def put_object(self, Bucket, Key, Body, ContentType, **condition):
        assert Bucket == publish.BUCKET and ContentType == "application/json"
        if condition == {"IfNoneMatch": "*"}:
            if Key in self.objects:
                raise ValueError("exists")
        elif condition.get("IfMatch") != self.get_object(Bucket, Key)["ETag"]:
            raise ValueError("stale switch")
        self.objects[Key] = Body

    def list_objects_v2(self, Bucket, Prefix, MaxKeys):
        return {"KeyCount": sum(k.startswith(Prefix) for k in self.objects)}

    def upload_file(self, path, bucket, key):
        assert bucket == publish.BUCKET and key not in self.objects
        self.objects[key] = Path(path).read_bytes()

    def download_file(self, bucket, key, path):
        Path(path).write_bytes(self.get_object(bucket, key)["Body"].read())


@pytest.fixture
def index(tmp_path):
    path = tmp_path / "index"
    path.mkdir()
    for name in publish.FILES:
        (path / name).write_bytes(b"original")
    (path / "meta.json").write_text(json.dumps(dict(schema="geocoder-proto-split-v1",
        suggestions="prefix-v1", address_grid="address-grid-v1.bin", records=7)))
    return path


def test_interruption_corruption_and_rollback(index, tmp_path, monkeypatch):
    store = Store()
    def stage(attempt):
        manifest = publish.inventory(index, "2026-12-16.0", 777, attempt)
        publish.stage(store, index, manifest)
        return manifest["prefix"]

    def fail(*_):
        raise RuntimeError("interrupted")

    with monkeypatch.context() as patch:
        patch.setattr(store, "upload_file", fail)
        with pytest.raises(RuntimeError):
            stage(1)
    with pytest.raises(ValueError, match="already in use"):
        stage(1)
    assert publish.ACTIVE not in store.objects
    first = stage(2)
    with pytest.raises(store.exceptions.NoSuchKey):
        publish.switch(store, first)
    with monkeypatch.context() as patch:
        patch.setattr(publish, "canary", fail)
        with pytest.raises(RuntimeError):
            publish.verify(store, first, tmp_path / "failed")
    assert first + "verified.json" not in store.objects
    monkeypatch.setattr(publish, "canary", lambda _: None)
    publish.verify(store, first, tmp_path / "one")
    publish.switch(store, first)
    pinned = publish.current(store)[0]
    second = stage(3)
    store.objects[second + "postings.bin"] = b"corrupt!"
    with pytest.raises(ValueError, match="checksum"):
        publish.verify(store, second, tmp_path / "bad")
    assert publish.current(store)[0] == pinned
    third, stale = stage(4), stage(5)
    publish.verify(store, third, tmp_path / "three")
    publish.switch(store, third)
    assert store.objects[pinned["prefix"] + "postings.bin"] == b"original"
    with pytest.raises(ValueError, match="changed"):
        publish.switch(store, stale)
    with pytest.raises(ValueError, match="changed"):
        publish.switch(store, first, rollback=True)
    publish.switch(store, third, rollback=True)
    assert publish.current(store)[0]["prefix"] == first
    with pytest.raises(ValueError, match="changed"):
        publish.switch(store, stale)


def test_first_rollback_and_concurrent_switch(index, tmp_path, monkeypatch):
    store = Store()
    manifest = publish.inventory(index, "2026-12-16.0", 777, 1)
    prefix = manifest["prefix"]
    publish.stage(store, index, manifest)
    monkeypatch.setattr(publish, "canary", lambda _: None)
    publish.verify(store, prefix, tmp_path / "copy")
    publish.switch(store, prefix)
    old = publish.current(store)[1]
    publish.switch(store, prefix, rollback=True)
    assert publish.current(store)[0]["prefix"] is None
    with pytest.raises(ValueError, match="stale switch"):
        publish.put(store, publish.ACTIVE, {}, old)
    with pytest.raises(ValueError, match="invalid"):
        publish.switch(store, "../outside/")


@pytest.fixture
def ready(index, tmp_path, monkeypatch):
    store = Store()
    monkeypatch.setattr(publish, "canary", lambda _: None)

    def make(attempt, legacy=False):
        manifest = publish.inventory(index, "2026-12-16.0", 999, attempt)
        prefix = manifest["prefix"]
        publish.stage(store, index, manifest)
        publish.verify(store, prefix, tmp_path / f"copy-{attempt}")
        if legacy:
            store.objects[prefix + "verified.json"] = publish.encode({"sha256": publish.digest(manifest)})
        store.data_reads.clear()
        return prefix

    return store, make


def test_promote_exact_candidate_and_roll_back_to_older_receipt(ready):
    store, make = ready
    original = make(1, legacy=True)
    immutable = store.objects.copy()
    state, report = publish.inspect(store, original)
    assert report["streamed"] and set(store.data_reads) == {original + name for name in publish.FILES}
    assert store.objects == immutable
    store.data_reads.clear()
    publish.switch(store, original, expected=state)
    assert not store.data_reads
    second = make(2)
    immutable = store.objects.copy()
    state, report = publish.inspect(store, second)
    assert report["prefix"] == second and report["active"] == original and not report["streamed"]
    assert store.objects == immutable
    publish.switch(store, second, expected=state)
    assert publish.current(store)[0]["prefix"] == second
    publish.switch(store, second, rollback=True)
    assert publish.current(store)[0]["prefix"] == original
    assert not store.data_reads
    assert all(store.objects[key] == value for key, value in immutable.items() if key != publish.ACTIVE)
    with pytest.raises(ValueError, match="changed since staging"):
        publish.switch(store, second, expected=state)


@pytest.mark.parametrize("key", ["postings.bin", "claim.json", "verified.json", "manifest.json"])
def test_lost_evidence_during_approval_cannot_switch(ready, key):
    store, make = ready
    prefix = make(1)
    state, _ = publish.inspect(store, prefix)
    del store.objects[prefix + key]
    with pytest.raises(store.exceptions.NoSuchKey):
        publish.switch(store, prefix, expected=state)
    assert publish.ACTIVE not in store.objects


def test_competing_promotion_between_approval_and_final_write_wins(ready, monkeypatch):
    store, make = ready
    first = make(1)
    publish.switch(store, first)
    second, competing = make(2), make(3)
    state, _ = publish.inspect(store, second)
    put = store.put_object

    def concurrent_put(**kwargs):
        monkeypatch.setattr(store, "put_object", put)
        publish.switch(store, competing)
        put(**kwargs)

    monkeypatch.setattr(store, "put_object", concurrent_put)
    with pytest.raises(ValueError, match="stale switch"):
        publish.switch(store, second, expected=state)
    assert publish.current(store)[0]["prefix"] == competing


@pytest.mark.parametrize("legacy", [True, False])
def test_rejects_same_size_corruption_before_and_after_inspection(ready, legacy):
    store, make = ready
    prefix = make(1, legacy)
    state, _ = publish.inspect(store, prefix)
    store.objects[prefix + "postings.bin"] = b"corrupt!"
    with pytest.raises(ValueError, match="checksum|changed"):
        publish.inspect(store, prefix)
    with pytest.raises(ValueError, match="changed"):
        publish.switch(store, prefix, expected=state)
    assert publish.ACTIVE not in store.objects


def test_change_during_canary_cannot_receive_receipt(index, tmp_path, monkeypatch):
    store = Store()
    manifest = publish.inventory(index, "2026-12-16.0", 777, 1)
    prefix = manifest["prefix"]
    publish.stage(store, index, manifest)

    def alter(_):
        store.objects[prefix + "postings.bin"] = b"corrupt!"

    monkeypatch.setattr(publish, "canary", alter)
    with pytest.raises(ValueError, match="during verification"):
        publish.verify(store, prefix, tmp_path / "copy")
    assert prefix + "verified.json" not in store.objects


def test_unbound_legacy_rollback_and_drifted_legacy_target_fail_closed(ready):
    store, make = ready
    first = make(1, legacy=True)
    state, _ = publish.inspect(store, first)
    publish.switch(store, first, expected=state)
    second = make(2)
    publish.switch(store, second)
    active = publish.current(store)[0]
    assert active["previous_snapshot"] == state
    original = store.objects[publish.ACTIVE]
    del active["previous_snapshot"]
    store.objects[publish.ACTIVE] = publish.encode(active)
    with pytest.raises(ValueError, match="lacks an inspected snapshot"):
        publish.switch(store, second, rollback=True)
    store.objects[publish.ACTIVE] = original
    store.objects[first + "postings.bin"] = b"corrupt!"
    with pytest.raises(ValueError, match="changed since inspection"):
        publish.switch(store, second, rollback=True)
    assert store.objects[publish.ACTIVE] == original


def test_cli_requires_inspected_snapshot_and_rechecks_v1(ready, tmp_path, monkeypatch):
    store, make = ready
    prefix = make(1)
    another = make(2)
    output = tmp_path / "output"
    monkeypatch.setenv("GITHUB_OUTPUT", str(output))
    monkeypatch.setattr(publish, "client", lambda: store)
    health = {"status": "ok", "overture_release": "2026-12-16.0"}
    monkeypatch.setattr(proto_release_check, "fetch", lambda _: json.dumps(health))

    def run(operation, prefix, *extra):
        monkeypatch.setattr(sys, "argv", ["proto_publish", operation, "--prefix", prefix, *extra])
        publish.main()

    run("inspect", prefix)
    assert publish.ACTIVE not in store.objects
    state = output.read_text().strip().removeprefix("snapshot=")
    with pytest.raises(SystemExit):
        run("promote", prefix)
    with pytest.raises(ValueError, match="since inspection"):
        run("promote", another, "--snapshot", state)
    health["overture_release"] = "2027-01-15.0"
    with pytest.raises(ValueError, match="V1"):
        run("promote", prefix, "--snapshot", state)
    assert publish.ACTIVE not in store.objects
    health["overture_release"] = "2026-12-16.0"
    run("promote", prefix, "--snapshot", state)
    assert publish.current(store)[0]["prefix"] == prefix
    health["status"] = "unavailable"
    run("rollback", prefix)
    assert publish.current(store)[0]["prefix"] is None
