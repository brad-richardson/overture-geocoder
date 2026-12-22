import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent.parent / "scripts"))

import rebuild_release_gate as gate  # noqa: E402


CATALOG = {
    "links": [
        {"rel": "root", "href": "./catalog.json"},
        {"rel": "child", "href": "./2026-11-25.0/collection.json", "latest": True},
        {"rel": "child", "href": "./2026-10-25.0/collection.json"},
    ]
}


def test_current_version_is_the_latest_child():
    assert gate.current_version(CATALOG) == "2026-11-25.0"
    assert gate.current_version({"links": [{"rel": "child", "href": "./x/c.json"}]}) is None
    assert gate.current_version({}) is None


def test_same_release_skips():
    build, reason = gate.decide("2026-11-18.0", {"overture_release": "2026-11-18.0"})
    assert build is False
    assert "skipping" in reason


def test_new_release_builds():
    assert gate.decide("2026-12-16.0", {"overture_release": "2026-11-18.0"})[0] is True


def test_every_unknown_fails_open_to_building():
    assert gate.decide("", {"overture_release": "2026-11-18.0"})[0] is True
    assert gate.decide("2026-11-18.0", None)[0] is True
    assert gate.decide("2026-11-18.0", {})[0] is True
    assert gate.decide("2026-11-18.0", {"overture_release": ""})[0] is True


def test_cli_emits_github_output_and_tolerates_missing_meta(tmp_path, capsys):
    meta = tmp_path / "id-meta.json"
    meta.write_text(json.dumps({"overture_release": "2026-11-18.0"}))
    assert gate.main(["decide", "--latest-release", "2026-11-18.0", "--id-meta", str(meta)]) == 0
    assert capsys.readouterr().out.strip() == "build=false"

    missing = tmp_path / "absent.json"
    assert gate.main(["decide", "--latest-release", "2026-11-18.0", "--id-meta", str(missing)]) == 0
    assert capsys.readouterr().out.strip() == "build=true"

    catalog = tmp_path / "catalog.json"
    catalog.write_text(json.dumps(CATALOG))
    assert gate.main(["current-version", str(catalog)]) == 0
    assert capsys.readouterr().out.strip() == "2026-11-25.0"
