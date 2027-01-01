"""Fault injection for the V2-only release protocol. No account or network."""
import io
import json
from pathlib import Path

import pytest

from scripts import proto_publish as publish


class Store:
    class exceptions:
        class NoSuchKey(Exception):
            pass

    def __init__(self):
        self.objects = {}

    def get_object(self, Bucket, Key):
        assert Bucket == publish.BUCKET
        if Key not in self.objects:
            raise self.exceptions.NoSuchKey()
        return {"Body": io.BytesIO(self.objects[Key]), "ETag": str(hash(self.objects[Key]))}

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
