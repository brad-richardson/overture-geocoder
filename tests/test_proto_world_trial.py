from scripts.proto_world_trial import PARTS, plan, select_files

import pytest


def test_plan():
    assert plan("", "notes\n\nWorld trial: base streets") == ["base", "streets"]
    assert plan("places-0", "") == ["places-0"]
    assert len(plan("all", "")) == 2 * PARTS + 3
    for request in ("", "base base", "places-8", "base\ninvalid", "all streets"):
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
