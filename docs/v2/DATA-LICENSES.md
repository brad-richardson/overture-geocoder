# V2 data credits and reuse

Reviewed January 2, 2027 for the [verified experimental index](https://github.com/brad-richardson/overture-geocoder/actions/runs/53206439294)
built from [Overture 2026-12-16.0](https://docs.overturemaps.org/blog/2026/12/16/release-notes/).
The [MIT license](../../LICENSE) applies to the code. The data retains
its [theme and source terms](https://docs.overturemaps.org/attribution/).
This is a developer checklist. Some license questions need legal review.

## Displaying results

Keep a visible credit with search results, suggestions and map displays.
Start with this wording in a web client.

> © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright),
> [Overture Maps Foundation](https://docs.overturemaps.org/attribution/) ·
> [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/) for OSM data

V2 [returns](../../crates/geocoder-proto/src/api.rs) the credit text in
`geocoding.attribution` and the Overture source list in `geocoding.licence`.
The latter is a directory of terms. Preserve a path to the additional
credits below. [OSMF's geocoding guidance](https://osmfoundation.org/wiki/Licence/Attribution_Guidelines#Geocoding_(search))
covers both the provider and the app incorporating the geocoder.

**Australian addresses and mailing.** G-NAF © Geoscape Australia,
licensed by the Commonwealth of Australia. Before using G-NAF to generate
addresses for sending mail, verify that each can receive mail using a
source independent of G-NAF. A successful lookup cannot establish that.
See the [government fact sheet](https://data.gov.au/data/dataset/19432f89-dc3a-4ef3-b943-5326ef1dbecc/resource/9a8f6baa-f790-49a0-84b1-3cb39a6a1b88/download/fact-sheet-open-g-naf-use-restriction.pdf)
and [G-NAF agreement, sections 2–3](https://data.gov.au/data/dataset/19432f89-dc3a-4ef3-b943-5326ef1dbecc/resource/09f74802-08b1-4214-a6ea-3591b2753d30/download/20160226-eula-open-g-naf.pdf).

## Terms by input

The [world build](../../scripts/proto_release_check.py) uses ten input
types from six themes. Public layers can draw on several themes. For
example, locality names on a street can come from division polygons.

| Input | Uses in V2 | Credits and terms to check |
| --- | --- | --- |
| [Transportation](https://docs.overturemaps.org/attribution/#transportation) | Named road segments grouped into streets | ODbL. OpenStreetMap contributors and TomTom. |
| [Buildings](https://docs.overturemaps.org/attribution/#buildings) | Named buildings | ODbL. Follow the additional credits, including Google Open Buildings, Esri Community Maps, Microsoft, Spain's IGN and Vancouver. |
| [Divisions](https://docs.overturemaps.org/attribution/#divisions) | Division points, areas, containment and hierarchy | ODbL. Additional credits include geoBoundaries, Esri Community Maps, LINZ and Microsoft Maps Entity Variant Names. |
| [Base](https://docs.overturemaps.org/attribution/#base) | Named water, land, land use and infrastructure | ODbL. The publisher lists sources for the whole theme. The V2 search build omits land cover and bathymetry. |
| [Places](https://docs.overturemaps.org/attribution/#places) | POIs and selected suggestions | Multiple sources per place. Preserve the notices below. |
| [Addresses](https://docs.overturemaps.org/attribution/#addresses) | Address points, street groups and postcodes | Terms vary within countries. See the jurisdiction checks below. |

[ID lookup](../../scripts/build_id_index.py) also uses V1's snapshot of the
[GERS registry](https://docs.overturemaps.org/gers/registry/) plus release
addresses and base features. A locator can refer to a historical record
or a type outside V2 search. Keep `id_index_version`, `last_seen_release`
and theme metadata when available. Administrative reverse uses V1's build.
See [version semantics](../api/README.md#versions-and-identity).

### Places and redistribution

Run the [manual notice collector](../../scripts/proto_notices.py) from
the repository root with `python3 -m scripts.proto_notices OUTDIR`. Review
`manifest.json` and include the applicable copies with your distribution.
It collects Foursquare's `NOTICE.txt`, `Apache-2.0.txt` and
`CDLA-Permissive-2.0.txt` into a new directory. It checks each digest
before writing and records the retrieval date and links. If a digest
changes, review the source and extraction before replacing the pin.
The tool does not publish these files. Other sources need separate review.

- **Foursquare OS Places**. Overture credits © 2024 Foursquare Labs, Inc.
  The publisher's current notice carries 2026. Keep both. Overture converted
  these records to its schema. V2 selects fields, normalizes names, rounds
  positions and adds ranking and locality information. The
  [Foursquare NOTICE](https://opensource.foursquare.com/places-notice-txt/)
  asks that the full notice be preserved and recommends a prominent copy
  in API developer documentation. When redistributing covered material,
  supply the [Apache 2.0 license](https://www.apache.org/licenses/LICENSE-2.0)
  and preserve applicable notices and modification statements under section 4.
- **CDLA Permissive 2.0** covers sources including Meta, Microsoft and
  BrightQuery. Make the [agreement text](https://cdla.dev/permissive-2-0/)
  available with shared data, including modified data. Section 3 treats
  computational results separately. Do not assume copying a name, address
  or coordinate qualifies for that exception.
- **AllThePlaces** uses [CC0](https://creativecommons.org/publicdomain/zero/1.0/).
  Other contributions to the same feature may carry additional terms.

### Address and other source checks

The [December source inventory](../../benchmarks/2027-01-02-v2-address-sources.csv)
accounts for 475,287,173 input points across 41 country codes and 449
datasets, including 15,764,215 Australian points. Country totals agree
with the [coverage audit](../../benchmarks/2026-12-31-address-coverage.csv).
102 datasets covering 181,629,350 rows use `LicenseRef-Proprietary`.
This label alone cannot determine redistribution rights. For example,
Brazilian state files carry that label while [Overture lists IBGE under CC0](https://docs.overturemaps.org/attribution/#brazil).
Check the actual terms and resolve differences with the publisher.

These counts describe the input. The
[address fetch](../../scripts/proto_address_trial.py) drops `sources` and
[place projection](../../scripts/proto_project_places.py) uses source count
for ranking. Neither returns a per-feature list of rights holders.

- For [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode.en)
  material across themes, retain supplied credits and notices, identify
  changes and provide relevant source and license links. Section 3 allows
  a linked resource when reasonable for the medium.
- For [Canada](https://docs.overturemaps.org/attribution/#canada), distinguish
  the National Address Register, Yukon and Quebec. The
  [Statistics Canada licence](https://www.statcan.gc.ca/en/reference/licence)
  gives different acknowledgements for reproductions and adaptations.
- For the [United States](https://docs.overturemaps.org/attribution/#united-states),
  review the [USDOT NAD disclaimer](https://www.transportation.gov/mission/open/gis/national-address-database/national-address-database-nad-disclaimer)
  and local terms. [Kent County](https://www.kentcountymi.gov/DocumentCenter/View/6837/Terms-and-Conditions-of-Use-PDF)
  and [Muskegon County](https://maps.muskegoncountygis.com/open_data/documents/MCGIS_Data_Download_Use_Agreement.pdf)
  in Michigan specify notices, disclaimers and restrictions on alteration
  in sections 5–8. The input includes 229,064 `us/mi/kent` and 84,150
  `us/mi/muskegon` records. Confirm downstream applicability of sections
  7 and 8 to the transformation and public service, including required
  notice wording. These examples do not exhaust the list.

## Checks before wider public use

1. **Review the combined index under ODbL.** The [OSMF geocoding guideline](https://osmfoundation.org/wiki/Licence/Community_Guidelines/Geocoding_-_Guideline)
   treats individual geocoding results as insubstantial. Reconstructing a
   substantial part of a database from stored results is different. A
   public geocoder can also trigger obligations on the underlying database
   even if its files stay private. V2 [groups road segments](../../scripts/proto_project_streets.py)
   and [joins division information](../../scripts/proto_stamp_divisions.py).
   The [Overture Places guide](https://docs.overturemaps.org/guides/places/#sources-and-licensing)
   flags potential share-alike implications when joining Places to OSM.
   Check which data remains [independent](https://osmfoundation.org/wiki/Licence/Community_Guidelines/Collective_Database_Guideline_Guideline)
   and whether other terms are compatible. If derivative database duties
   apply, [ODbL sections 4.3–4.6](https://opendatacommons.org/licenses/odbl/1-0/)
   address credit, share-alike and an offer of the database or a complete
   machine-readable set of changes or method, including added content.
   Verify that recipients can actually obtain what the offer describes.
2. **Keep a release-specific source inventory.** Before projection, compare
   all source entries with the publisher's credits, including nulls, new
   providers and local terms. Keep the inventory with the release evidence.
   Country, layer and the first source alone cannot identify every credit.
3. **Provide the applicable notices and license copies.** Preserve source
   URLs, dates and modifications with each release. Links in this checklist
   alone do not supply a complete redistribution package. Review the same
   questions before sharing index files or bulk exports.

### Evidence for the December review

The address inventory used the 64 source files before projection. For
row groups with one non-null value per row and identical minimum and
maximum values for each of country, dataset and license, use the row
count. For mixed groups, read only those three columns. To reproduce
with DuckDB on the original files, check that the first query returns
zero for this release. If it does not, inspect all sources separately
and distinguish rows from contributions.

```sql
SELECT count(*) FROM read_parquet('theme=addresses/type=address/*.parquet')
WHERE len(sources) IS DISTINCT FROM 1
   OR country IS NULL OR sources[1].dataset IS NULL OR sources[1].license IS NULL;

SELECT '2026-12-16.0' AS release, country, sources[1].dataset AS dataset,
       sources[1].license AS license, count(*) AS input_rows
FROM read_parquet('theme=addresses/type=address/*.parquet')
GROUP BY ALL ORDER BY country, dataset, license;
```

A local scan of the December Parquet inputs found 97,416,284 of 99,022,406
places eligible for projection, with 14 distinct dataset and license pairs.
Of these, 10,267,654 rows listed both Foursquare and a CDLA source. A source
entry indicates a contribution somewhere in the record. It cannot establish
which output field used it. The division and division area files both listed
`DadosAbertos` under CC0 in addition to the sources on Overture's divisions
page. This review did not enumerate every contributor to the served index.

To repeat the mixed-source count in DuckDB, run against the release root
containing the Parquet files.

```sql
WITH eligible AS (
  SELECT list_transform(sources, lambda s: s.dataset) AS datasets,
         list_transform(sources, lambda s: s.license) AS licenses
  FROM read_parquet('theme=places/type=place/*.parquet')
  WHERE length(trim(names."primary")) > 0 AND bbox.xmin IS NOT NULL
    AND coalesce(operating_status, 'open') <> 'permanently_closed'
)
SELECT count(*) AS eligible_places,
       count(*) FILTER (WHERE list_contains(datasets, 'Foursquare')
                         AND list_contains(licenses, 'CDLA-Permissive-2.0')) AS mixed
FROM eligible;
```
