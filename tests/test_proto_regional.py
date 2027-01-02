"""Regional projection must preserve context while bounding work."""

import sys

import pytest


def test_regional_divisions_keep_parents_and_intersecting_areas(tmp_path, monkeypatch):
    duckdb = pytest.importorskip("duckdb")
    from scripts import proto_project_divisions as divisions

    root = tmp_path / "release/theme=divisions"
    for part in ("division", "division_area"):
        (root / f"type={part}").mkdir(parents=True)
    with duckdb.connect() as db:
        db.execute(
            """
            COPY (
                SELECT id, {'primary': id, 'common': MAP {'en': id}, 'rules': [{'value': id}]} AS names,
                       'locality' AS subtype, 'city' AS class, 'NL' AS country, 'NL-NH' AS region,
                       10 AS population, [[{'name': 'Parent', 'division_id': 'Parent'}]] AS hierarchies,
                       {'xmin': x, 'ymin': 52} AS bbox, {'prominence': 80} AS cartography
                FROM (VALUES ('Point', 5), ('Overlap', 7), ('Parent', 8), ('Outside', 9)) t(id, x)
            ) TO ? (FORMAT PARQUET)
        """,
            [str(root / "type=division/data.parquet")],
        )
        db.execute(
            """
            COPY (SELECT 'Overlap' AS division_id, TRUE AS is_land,
                         {'xmin': 5, 'ymin': 52, 'xmax': 8, 'ymax': 53} AS bbox)
            TO ? (FORMAT PARQUET)
        """,
            [str(root / "type=division_area/data.parquet")],
        )
    target = tmp_path / "rows.tsv"
    args = ["divisions", "--release", "release", "--local-root", str(tmp_path), "--output", str(target)]

    def rows(*extra):
        monkeypatch.setattr(sys, "argv", [*args, *extra])
        assert divisions.main() == 0
        return {row.split("\t")[0]: row for row in target.read_text().splitlines()}

    all_rows = rows()
    regional = rows("--bbox", "4", "51", "6", "53")
    assert set(regional) == {"Point", "Overlap", "Parent"}
    assert all(all_rows[key] == row for key, row in regional.items())


def test_regional_base_rejects_distant_center_even_if_envelope_touches(tmp_path, monkeypatch):
    duckdb = pytest.importorskip("duckdb")
    from scripts import proto_project_base as base

    with duckdb.connect() as db:
        db.execute(
            """
            COPY (SELECT id, id AS name, 'island' AS class, MAP {'en': id} AS common,
                         NULL::VARCHAR AS wikidata, -1 AS ymin, 1 AS ymax, xmin, xmax
                  FROM (VALUES ('local', 4, 6), ('wrap', -179, 179)) t(id, xmin, xmax))
            TO ? (FORMAT PARQUET)
        """,
            [str(tmp_path / "land.parquet")],
        )
    target = tmp_path / "base.tsv"
    monkeypatch.setattr(base, "ADMIT", {"land": base.ADMIT["land"]})
    monkeypatch.setattr(
        sys, "argv", ["base", "--base-dir", str(tmp_path), "--output", str(target), "--bbox", "4", "-2", "6", "2"]
    )
    assert base.main() == 0
    assert [r.split("\t")[0] for r in target.read_text().splitlines()] == ["base:local"]
