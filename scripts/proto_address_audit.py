"""Compare raw Overture address fields across two public releases.

Emit aggregate counts only. 'source' is the first source listed, not
necessarily the contributor of a particular field. Compare by address ID
within a country, without treating ID changes as actual address changes.
"""
import json
import shutil
import sys
from pathlib import Path

from scripts.proto_address_trial import database

PAIR = ("2026-11-18.0", "2026-12-16.0")
BUCKETS = 32


def report(label, cursor):
    for row in cursor.fetchall():
        print(label, json.dumps(row, ensure_ascii=False, separators=(",", ":")))


def project(db, files, folder):
    if not files or len(files) != len(set(files)):
        raise ValueError("missing or duplicate source files")
    dest = folder / "data"
    dest.mkdir(parents=True)
    total = 0
    for i, src in enumerate(files):
        total += db.execute("""
            COPY (
                SELECT id::UUID AS id, country, sources[1].dataset AS provider,
                       (coalesce(trim(street),'') = '')::INTEGER +
                       2 * (coalesce(trim(number),'') = '')::INTEGER AS missing,
                       street IS NULL AS null_street, number IS NULL AS null_number,
                       coalesce(trim(postcode),'') <> '' AS has_postcode,
                       coalesce(trim(unit),'') <> '' AS has_unit,
                       coalesce(trim(address_levels[-1].value),'') <> ''
                           OR coalesce(trim(postal_city),'') <> '' AS has_locality
                FROM read_parquet(?)
            ) TO ? (FORMAT PARQUET, COMPRESSION ZSTD)
        """, [src, str(dest / f"{i}.parquet")]).fetchone()[0]
    if not total:
        raise ValueError("no addresses")
    print(f"COVERAGE release={folder.name} files={len(files)} rows={total}")
    db.execute(f"CREATE OR REPLACE VIEW points AS FROM read_parquet('{dest}/*.parquet')")
    report("FIELDS", db.execute("""
        SELECT ?, country, missing, count(*), sum(null_street), sum(null_number),
               sum(has_postcode), sum(has_unit), sum(has_locality)
        FROM points GROUP BY ALL ORDER BY 2, 3
    """, [folder.name]))
    report("SOURCE", db.execute("""
        SELECT ?, country, provider, count(*),
               count(*) FILTER (WHERE missing=1), count(*) FILTER (WHERE missing=2),
               count(*) FILTER (WHERE missing=3)
        FROM points GROUP BY ALL HAVING count(*) FILTER (WHERE missing<>0) >= 1000
        ORDER BY 2,4 DESC
    """, [folder.name]))
    db.execute(f"""
        COPY (SELECT id, country, missing, hash(id) % {BUCKETS} AS bucket FROM points)
        TO '{folder}/parts' (FORMAT PARQUET, PARTITION_BY (bucket))
    """)
    db.execute("DROP VIEW points")
    shutil.rmtree(dest)
    return total


def compare(db, before, after, expected):
    db.execute("CREATE TEMP TABLE changes(country VARCHAR, prior INTEGER, current_flag INTEGER, n BIGINT)")
    for bucket in range(BUCKETS):
        old, new = [f"{x}/parts/bucket={bucket}/*.parquet" for x in (before, after)]
        db.execute("""
            INSERT INTO changes
            SELECT country, a.missing, b.missing, count(*)
            FROM read_parquet(?) a FULL JOIN read_parquet(?) b USING (id,country)
            GROUP BY ALL
        """, [old, new])
    sums = db.execute("""
        SELECT sum(n) FILTER (WHERE prior IS NOT NULL),
               sum(n) FILTER (WHERE current_flag IS NOT NULL) FROM changes
    """).fetchone()
    if tuple(expected) != sums:
        raise ValueError(f"ID join changed totals {expected} to {sums}")
    report("MOVES", db.execute("""
        SELECT country, prior, current_flag, sum(n)
        FROM changes GROUP BY ALL ORDER BY 1,2,3
    """))
    print(f"CHECK reconciled={sums}")


def context(db, files, work):
    """How often could the remaining fields single out one partial point?

    This is a key-collision diagnostic, not ranked search. No coordinates,
    names or individual addresses are printed.
    """
    dest = work / "partial"
    dest.mkdir()
    for i, src in enumerate(files):
        db.execute("""
            COPY (
                WITH input AS (
                    SELECT country, lower(trim(street)) AS road, lower(trim(number)) AS house,
                           coalesce(nullif(lower(trim(address_levels[-1].value)), ''),
                                    lower(trim(postal_city)), '') AS town,
                           coalesce(lower(trim(postcode)), '') AS zip
                    FROM read_parquet(?)
                )
                SELECT country, town, zip, coalesce(road, '') = '' AS no_street,
                       coalesce(nullif(road, ''), house) AS term
                FROM input
                WHERE (coalesce(road, '') = '') <> (coalesce(house, '') = '')
            ) TO ? (FORMAT PARQUET, COMPRESSION ZSTD)
        """, [src, str(dest / f"{i}.parquet")])
    # Group within each class of partial address, not across complete
    # addresses, shops, etc. Ignore the ZIP only in the first comparison.
    db.execute(f"CREATE VIEW partial AS FROM read_parquet('{dest}/*.parquet')")
    for key in ("town", "zip", "town, zip"):
        ok = " AND ".join(f"{column} <> ''" for column in key.split(", "))
        report("CONTEXT", db.execute(f"""
            WITH groups AS (
                SELECT country, no_street, term, {key}, count(*) AS n
                FROM partial GROUP BY ALL
            )
            SELECT '{key}', country, no_street, sum(n),
                   sum(CASE WHEN {ok} THEN n ELSE 0 END),
                   count(*) FILTER (WHERE {ok} AND n=1),
                   sum(CASE WHEN {ok} AND n>=10 THEN n ELSE 0 END),
                   sum(CASE WHEN regexp_matches(term, '[0-9]') THEN n ELSE 0 END)
            FROM groups GROUP BY ALL ORDER BY 2, 3
        """))


def main(work, context_only=False):
    work.mkdir()
    db = database(work)
    db.execute("INSTALL httpfs; LOAD httpfs; SET s3_region='us-west-2'; SET http_retries=8")
    counts = []
    for release in (PAIR[-1:] if context_only else PAIR):
        root = f"s3://overturemaps-us-west-2/release/{release}/theme=addresses/type=address"
        files = sorted(row[0] for row in db.execute("SELECT file FROM glob(?)", [root + "/*.parquet"]).fetchall())
        if context_only:
            if not files or len(files) != len(set(files)):
                raise ValueError("missing or duplicate source files")
            print(f"COVERAGE release={release} files={len(files)}")
            return context(db, files, work)
        counts.append(project(db, files, work / release))
    compare(db, work / PAIR[0], work / PAIR[1], counts)


if __name__ == "__main__":
    main(Path(sys.argv[1]), context_only=sys.argv[2] == "context")
