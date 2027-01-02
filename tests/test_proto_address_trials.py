"""Small offline fixtures for the world address trials."""
import json
import shutil

import pytest

from scripts import proto_address_audit as audit
from scripts import proto_integrated as integrated


def test_us_state_only_addresses_use_postal_city():
    duckdb = pytest.importorskip("duckdb")
    from scripts.proto_export_addresses import locality_columns

    region, city = locality_columns()
    with duckdb.connect() as db:
        rows = db.execute(f"""
            SELECT {region}, {city}
            FROM (VALUES
                (1, 'US', [{{'value': ' AZ '}}], ' Parker '),
                (2, 'US', [{{'value': 'OH'}}, {{'value': 'BLENDON TWP'}}], 'WESTERVILLE'),
                (3, 'US', [{{'value': 'NY'}}], NULL),
                (4, 'US', [{{'value': 'OH'}}], '   '),
                (5, 'US', [{{'value': 'Parker'}}], 'Other'),
                (6, 'CA', [{{'value': 'ON'}}], 'Other'),
                (7, 'US', [], 'Parker'),
                (8, 'US', NULL, NULL)
            ) t(i, country, address_levels, postal_city)
            ORDER BY i
        """).fetchall()
    assert rows == [
        ("AZ", "Parker"), ("OH", "BLENDON TWP"), ("", "NY"), ("", "OH"),
        ("", "Parker"), ("", "ON"), ("", "Parker"), ("", ""),
    ]


def test_postal_aliases_are_limited_to_us_townships():
    duckdb = pytest.importorskip("duckdb")
    from scripts.proto_export_addresses import postal_alias_column

    with duckdb.connect() as db:
        rows = db.execute(f"""
            SELECT {postal_alias_column()}
            FROM (VALUES
                (1, 'US', [{{'value':'OH'}}, {{'value':'BLENDON TWP'}}], ' Westerville '),
                (2, 'US', [{{'value':'NJ'}}, {{'value':'Mercer, Hamilton Township'}}], 'Hamilton'),
                (3, 'US', [{{'value':'OH'}}, {{'value':'Green'}}], 'Other'),
                (4, 'CA', [{{'value':'ON'}}, {{'value':'Green Township'}}], 'Other'),
                (5, 'US', [{{'value':'OH'}}, {{'value':'Blank TWP'}}], NULL),
                (6, 'US', [{{'value':'OH'}}, {{'value':'Same TWP'}}], 'Same Twp')
            ) t(i, country, address_levels, postal_city)
            ORDER BY i
        """).fetchall()
    assert [row[0] for row in rows] == ["westerville", "hamilton", "", "", "", ""]


def test_partial_points(tmp_path, monkeypatch, capsys):
    duckdb = pytest.importorskip("duckdb")
    monkeypatch.setattr(audit, "BUCKETS", 1)
    before, after = tmp_path / "before", tmp_path / "after"
    with duckdb.connect() as db:
        db.execute("""
            CREATE TABLE fixture AS
            SELECT n::VARCHAR AS row_num,
                   'US' AS country, [{'dataset': 'fixture'}] AS sources,
                   [{'value': '  '}] AS address_levels, 'City' AS postal_city,
                   '12345' AS postcode, '' AS unit, street, number
            FROM (VALUES (1, 'Main', '1'), (2, ' MAIN ', NULL), (3, 'main', ' '),
                         (4, NULL, 'North'), (5, ' ', NULL)) t(n, street, number)
        """)
        counts = []
        for folder in (before, after):
            source = str(folder.with_suffix(".parquet"))
            db.execute("""
                COPY (SELECT *, '00000000-0000-4000-8000-00000000000' || row_num AS id
                      FROM fixture) TO ? (FORMAT PARQUET)
            """, [source])
            counts.append(audit.project(db, [source], folder))
            db.execute("UPDATE fixture SET number = '1' WHERE row_num = '5'")
        audit.compare(db, before, after, counts)
        audit.context(db, [source], tmp_path)

    lines = capsys.readouterr().out.splitlines()

    def records(tag):
        return [json.loads(line.split(" ", 1)[1]) for line in lines if line.startswith(tag + " ")]

    assert counts == [5, 5]
    assert ["before", "US", 2, 2, 0, 1, 2, 0, 2] in records("FIELDS")
    assert ["US", 3, 1, 1] in records("MOVES")
    assert ["town, zip", "US", False, 2, 2, 0, 0, 0] in records("CONTEXT")
    assert ["town, zip", "US", True, 2, 2, 2, 0, 1] in records("CONTEXT")


@pytest.mark.skipif(not shutil.which("zstd"), reason="requires zstd CLI")
def test_restore_checks_number_bytes(tmp_path):
    path = tmp_path / "numbers.bin"
    path.write_bytes(b"sample")
    integrated.pack(path)
    assert not path.exists()
    integrated.restore(path)
    assert path.read_bytes() == b"sample"
    integrated.pack(path)
    (tmp_path / "pieces/sha256").write_text("wrong")
    with pytest.raises(ValueError, match="number blocks changed"):
        integrated.restore(path)
