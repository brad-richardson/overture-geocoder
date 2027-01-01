from scripts.proto_world_trial import PARTS, plan, select_files

import pytest


def test_plan():
    assert plan("", "notes\n\nWorld trial: base streets") == ["base", "streets"]
    assert plan("places-0", "") == ["places-0"]
    assert plan("", "World trial: combined") == ["combined"]
    assert plan("", "World trial: addresses") == ["addresses"]
    assert plan("addresses-all", "") == ["addresses-all"]
    assert plan("", "World trial: integrated") == ["integrated"]
    assert plan("audit", "") == ["audit"]
    assert len(plan("all", "")) == 2 * PARTS + 3
    for request in ("", "base base", "places-8", "base\ninvalid", "all streets", "combined base", "addresses streets"):
        with pytest.raises(ValueError):
            plan(request, "")


def test_shards_cover_every_file_once():
    for n in (PARTS, PARTS + 1, 21, 512):
        files = list(range(n))
        shards = [select_files(files[::-1], i) for i in range(PARTS)]
        assert sorted(sum(shards, [])) == files
        assert all(shards)
    for files, part in [([1] * PARTS, 0), ([1], 0), (list(range(PARTS)), PARTS)]:
        with pytest.raises(ValueError):
            select_files(files, part)


def test_combined_stages(monkeypatch, tmp_path):
    from scripts import proto_world_trial as trial

    monkeypatch.setattr(trial, "PARTS", 2)

    def project(release, part, work, prepare=False):
        if prepare:
            (work / "stamp-cache").mkdir()
        rows = work / "raw.tsv"
        rows.write_text(part + "\n")
        return rows

    def stage(label, *args):
        if label == "stamp":
            _, _, _, _, _, _, src, dest, *opts = args
            assert opts == (["--merge-streets"] if src.read_text() == "streets\n" else [])
            dest.write_text("stamped " + src.read_text())
        else:
            assert label == "aliases"
            buildings, src, dest = args[-3:]
            assert buildings.read_text().splitlines() == ["stamped buildings-0", "stamped buildings-1"]
            dest.write_text("joined " + src.read_text())

    monkeypatch.setattr(trial, "project", project)
    monkeypatch.setattr(trial, "stage", stage)
    work = tmp_path / "world"
    for step in ("divisions", "streets", "base", "buildings", "places"):
        trial.run("test", "combined", work, step)
    assert list(work.iterdir()) == [work / "rows.tsv"]
    assert (work / "rows.tsv").read_text().splitlines() == [
        "divisions", "stamped streets", "stamped base", "joined stamped places-0",
        "joined stamped places-1", "stamped buildings-0", "stamped buildings-1",
    ]


def test_reverse_source_check():
    from scripts.proto_address_trial import matches, nearest

    case = nearest(51.000072, 4.0, [("a", 51, 4), ("b", 51, 4), ("further", 51.001, 4)])
    assert case["ids"] == ["a", "b"]
    case["shapes"] = {"a": [True, True], "b": [True, True]}
    props = dict(id="b", type="house", layer="address", housenumber="2", street="Test", distance=0.00802)
    body = {"debug": {"certain": True}, "features": [
        {"geometry": {"coordinates": [4, 51]}, "properties": {"geocoding": props}},
    ]}
    assert matches(case, body)
    props["id"] = "further"
    assert not matches(case, body)
    props["id"] = "a"
    body["debug"]["certain"] = False
    assert not matches(case, body)


def test_integrated_reverse_opt_in(monkeypatch, tmp_path):
    from scripts import proto_world_trial as trial

    calls = []
    monkeypatch.setattr(trial, "stage", lambda *args: calls.append(args))
    assert plan("integrated-reverse", "") == ["integrated-reverse"]
    for step in ("index", "check"):
        trial.run("release", "integrated-reverse", tmp_path, step)
        trial.run("release", "integrated", tmp_path, step)
        assert calls[-2][1:4] == ("env", "SNAPPY_RECORDS=1", "WITH_REVERSE=1")
        assert calls[-2][4:] == calls[-1][1:]
        assert "WITH_REVERSE=1" not in calls[-1]


def test_split_world_profile(monkeypatch, tmp_path):
    from scripts import proto_world_trial as trial

    calls = []
    monkeypatch.setattr(trial, "stage", lambda *args: calls.append(args))
    assert plan("", "World trial: integrated-split") == ["integrated-split"]
    for step in ("numbers", "index", "check", "seal"):
        trial.run("release", "integrated-split", tmp_path, step)
        assert calls[-1][1:5] == ("env", "SNAPPY_RECORDS=1", "WITH_REVERSE=1", "SPLIT_SEARCH=1")
