# Worldwide addresses and reverse search on standard Actions runners

December 31, 2026. Experimental branch `v2/local-iteration`, release `2026-12-16.0`.

The [previous trial](2026-12-31-v2-world-trial.md) built a combined forward index with no addresses. These trials build the address data and reverse index on their own. Each job runs from an empty checkout on one standard `ubuntu-latest` runner (four cores, 15 GiB RAM, 85 to 89 GiB disk free). It needs no persistent machine, no credentials for Overture, no R2 access and no prebuilt input. Each uses the release reported by V1, which continues to provide ID lookup. Nothing is uploaded or deployed.

## Two ways to use the same release

- [Numbered streets](https://github.com/brad-richardson/overture-geocoder/actions/runs/52981795266) at 1f6eb01 keeps the existing rule requiring both a street and a house number. All 64 public files were read. The rule keeps 434,171,816 of 475,287,173 points (91.35%). All of those became reverse points. The input has 41,115,357 more rows with at least one of the two fields missing.
- [All points](https://github.com/brad-richardson/overture-geocoder/actions/runs/52988391575) at 7633a98 explicitly opts into incomplete points. A number without a street stays a number. A point without a number returns `layer=address` and `type=address` with no `housenumber`. A unit alone never becomes a house number. An unnamed street cannot identify a group, so each such source point gets its own record for division assignment.

**All 475,287,173 source rows became reverse points on a single standard runner.** Both jobs read the same 64-file listing and finished with zero reverse mismatches. These are two different coverage profiles of one release, not repeats of the same build.

| Source fields present | Source rows | All-points checks passed |
|---|---:|---:|
| Street and number | 434,171,816 | 2,115 |
| Number only | 7,037,262 | 461 |
| Street only | 34,078,095 | 474 |
| Neither | 0 | 0 |
| Total | 475,287,173 | 3,050 |

“Only” refers to street and number. These rows can have other fields, such as a locality, unit or postcode. The last column counts returned results by shape. The checks oversample incomplete records.

| Metric | Numbered streets | All points |
|---|---:|---:|
| Runner time from setup through cleanup | 39m29s | 40m48s |
| Source country codes | 41 | 41 |
| Number blocks | 17,107,638 | 24,969,015 |
| Blocks with a containing division | 17,096,500 | 24,955,780 |
| Postcode rows | 2,633,862 | 2,664,586 |
| House-number data | 13.63 GB | 14.83 GB |
| Reverse point file | 5.21 GB | 5.70 GB |
| Index directory including reverse and numbers | 25.49 GB | 28.58 GB |
| Minimum free disk | 52,917 MiB | 51,752 MiB |
| Highest process RSS, including mapped pages | 13.42 GiB | 13.20 GiB |
| Minimum host memory available | 8,047 MiB | 7,893 MiB |
| Peak swap used on host | 209 MiB | 460 MiB |
| Sample country codes | 31 | 32 |
| Correct reverse queries | 2,088 / 2,088 | 3,050 / 3,050 |
| Logical reads, median / 95th percentile | 4 / 6 | 4 / 6 |

A block is a group of addresses in storage, not necessarily a distinct real-world road. The largest block in the all-points job was 1,226,810 bytes. Source rows with no containing division remain in the index. Disk, available memory and swap are sampled every two seconds. Index directory size excludes source, temporary files and standalone postcode exports.

| Stage | Numbered streets | All points |
|---|---:|---:|
| Public address fetch | 579 s | 300 s |
| Source accounting and reference answers | 96 s | 118 s |
| Sort and write number blocks | 791 s | 944 s |
| Fetch divisions and assign containment | 355 s | 445 s |
| Build address records | 99 s | 122 s |
| Build reverse files | 415 s | 473 s |
| Check reverse API | 2 s | 3 s |

Fetch time varied by nearly five minutes. The total time difference alone understates the extra work needed for incomplete points. The all-points run sorted 53 runs, the largest with 26,055,980 rows. Both street index builds skipped zero records.

## How it fits

1. Read the global Parquet listing from Overture's public bucket, without any bounding box. Copy only the columns needed for addresses. Check the number of local rows against the number fetched. Calculate the reference sample from these input points before export.
2. Sort by country and ranges of regions, streaming each sorted run through a pipe to `proto-numbers`. Only one sorted run needs to be on disk beside the projected input. The 20-million-row target can be exceeded by a single large region, since a region is never split. The builder writes the existing V2 number blocks and postcode files.
3. Drop the address source, fetch the same release's division outlines, and assign locality information to the address records. Named streets share a record within the existing grouping key. This means division assignment for them uses a representative point. The reverse lookup uses the individual address coordinates.
4. Build the address street records in geographic order. `proto-reverse` emits a 12-byte entry for each point (lat, lon, record number), sorted geographically, and sparse lookup tables. A lookup follows the record to its number block. The trial checks street record counts before and after indexing and requires exactly 12 bytes of reverse point data per included source row.

## What the query checks establish

The job starts the native server on loopback and queries `/v2/reverse` with `layer=address`, `limit=1` and `radius=0.05` km. A deterministic sample by source ID tests the exact location and another point about 8 m north. The all-points run samples missing-field combinations more heavily. The answers are compared with a brute-force search over the original points near each seed. All source IDs tied at the nearest distance are accepted. Checks require a certain answer, matching ID, coordinates at the nearest distance, address layer, and appropriate presence of number and street. The all-points check also verifies the result type.

To bound the reference scan, seeds lie below 80 degrees absolute latitude and at least 0.001 degrees inside a 0.005 degree square. The nearest longitude edge is over 19 m away and the latitude edges are farther. The seed itself is within 8.1 m of each probe. All potentially closer source points are therefore in the selected square. Coordinates use the same seven decimal places as the export. The reference uses spherical distance. The API's local distance approximation and centimetre rounding allow up to 15 mm difference in the displayed distance.

These are checks of nearest-point retrieval. They do not establish postal validity, entrance accuracy, or which apartment a person intended at a shared coordinate. They also do not measure service latency, offshore or distant queries, combined forward and reverse hosting, or repeated monthly refreshes. A partial point can outrank a slightly farther complete address. For callers requiring a house number, keep the stricter profile until the preferred behavior for partial results is decided.

## Reproduction

On the experiment branch, include a line `World trial: addresses` or `World trial: addresses-all` in the push tip's commit message. The opt-in [workflow](../../.github/workflows/v2-world-trial.yml) records `COVERAGE`, `STAGE`, `PRESSURE` and `CHECK` lines in the job summary. The runner discards the index at job end.
