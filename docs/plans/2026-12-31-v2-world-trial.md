# Worldwide v2 forward indexing on GitHub Actions, December 31, 2026

This is an opt-in sizing experiment on `v2/local-iteration`. All inputs come from the public Overture release used by the v1 ID service, here `2026-12-16.0`. The jobs run on GitHub's standard `ubuntu-latest` image, with four cores, 15 GiB RAM and about 85 GiB disk free in these runs. The workflow requests only read access to the repository. It never publishes, switches, stores an artifact, or uses R2 credentials. There is no scheduled trigger.

## Independent builds

[Matrix run](https://github.com/brad-richardson/overture-geocoder/actions/runs/52871350343) at d2657ae and [base retry](https://github.com/brad-richardson/overture-geocoder/actions/runs/52872004070) at 0c31f42. The retry fixed a Python API incompatibility in the two base scripts on DuckDB 2.0.1. The other 18 jobs passed the first time.

| Input | Jobs | Projected rows | Longest job | Max stage RSS (GiB) | Max extra disk (MiB) |
|---|---:|---:|---:|---:|---:|
| Places | 8 | 97,416,284 | 4m40s | 3.31 | 8,675 |
| Named buildings | 8 | 8,566,001 | 3m42s | 6.63 | 490 |
| Divisions | 1 | 4,714,501 | 6m27s | 6.28 | 24,185 |
| Streets before locality merge | 1 | 26,856,660 | 19m34s | 6.28 | 12,650 |
| Selected base features | 1 | 1,450,358 | 8m20s | 6.70 | 989 |

Each job built a real forward index, compared the record count against the projected lines, started geocoder-local and searched for the first 32 records by name with their coordinates as a proximity hint. All 608 IDs appeared in the first six. These geographically clustered lookups are a smoke check. The gate requires a nonempty projection, an exact record count and at least one hit per job. Peak RSS comes from GNU time for individual stages. Extra disk is sampled from free space every two seconds.

Places and buildings each agreed on their source listing digest across eight runners. Taking every eighth file of the sorted listing covered all 16 place files and 512 building files. Streets used all 128 segment files in one job. Reading only named roads and the columns used by projection gave 94,752,301 segments in 3,625 MB. Keeping the grouping across files preserves representative segments and class votes. The 19 successful jobs used about 87 runner-minutes together, excluding release checks and the failed attempt.

These independent jobs skip containment, street merging by locality and enrichment from other themes. Their 139,003,804 rows and 940,295,448 postings describe separate indexes. They cannot simply be concatenated and served as one.

## Combined trial

The combined job prepares the world division outlines once, stamps the other rows with containing areas, merges streets by name within a locality, adds nearby building aliases to places and builds a single forward index. It discards each source partition as soon as possible. This profile leaves out the address export, postcode and house-number data, enrichment of places from base aliases, reverse geocoding, ID lookup and publication. It is deliberately narrower than the existing experimental v10.

The [first run](https://github.com/brad-richardson/overture-geocoder/actions/runs/52874042134) exposed a dependency the regional address export normally installed. The [retry](https://github.com/brad-richardson/overture-geocoder/actions/runs/52874534962) at 0d6ddcd installs DuckDB spatial directly.

The retry **passed** on a single standard runner. Job duration was 1h50m31s from setup to cleanup. The 24,632,922,477-byte input yielded 135,718,979 records with zero skipped, 32,630,262 terms and 980,846,613 postings. All 32 sampled IDs were found. Amsterdam, the Rotterd prefix, Rijksmuseum Amsterdam, Coolsingel Rotterdam and Domplein Utrecht all gave the expected first answer. These five queries cover a small part of the Netherlands.

| Stage | Elapsed | Rows after stage |
|---|---:|---:|
| Divisions and outlines | 5m39s | 4,714,501 |
| Streets | 18m55s | 23,571,835 |
| Base | 7m49s | 1,450,358 |
| Buildings | 19m25s | 8,566,001 |
| Places | 30m43s | 97,416,284 |
| Index and check | 27m36s | 135,718,979 |

The 3,284,825-row difference from the independent jobs is entirely the street merge. The index stage used 30 sorted posting runs, up to 40.18 GB of builder work files and 14.40 GiB peak RSS including mapped files. The minimum sampled disk space remaining on the runner was 25,584 MiB. The builder and the index share disk during the merge. The peak size of work files cannot be added to the final size to estimate the peak disk requirement.

### Repeat on a clean runner

[Run 52889141276](https://github.com/brad-richardson/overture-geocoder/actions/runs/52889141276) at 7253b8a passed in 2h28m10s, including 40m36s for the builder itself. It used the same release and engine as the previous run, with updated Actions setup steps, extra resource measurements and a larger query sample. Every logged source digest, coverage count and projected byte count matched. The builder again skipped zero rows. It reported identical counts for records, terms, postings, cells, fuzzy rows and locality rows. No output file hashes were compared. The 32 ID checks and five first-answer checks all passed again.

A single global search index works here because one job processes the full release, including the final global sort and postings merge. The independent partition trials play no role in that job. There is no outstanding step to combine their search results. This does not imply entity deduplication across all themes. A building and a POI at the same site can remain distinct records.

| Resource | First success | Repeat |
|---|---:|---:|
| Lowest free disk (MiB) | 25,584 | 25,811 |
| Builder peak RSS (GiB) | 14.40 | 14.72 |
| Lowest host MemAvailable (MiB) | unmeasured | 7,905 |
| Highest host swap used (MiB) | unmeasured | 1,915 |

Memory and swap figures from Linux are system-wide two-second samples. The builder maps large files, so much of its resident set can be file-backed. Swap was used during the final index step. The job times differed by 38 minutes. Two clean builds of one release show feasibility. They do not establish performance across monthly releases or on hosts without swap.

The [separate submitted-name check](2026-12-31-v2-viewport.md#independent-check-of-the-submitted-name-change) ran on the repeat runner against its newly built index. All 322 requests completed. The local v10 comparison uses the same search changes but a different index, including addresses and some different source data. Differences cannot be attributed to omitting addresses alone.

| Index | First | In five | In ten | Total logical reads |
|---|---:|---:|---:|---:|
| Local v10 | 167 | 194 | 200 | 25,282 |
| Hosted address-free build | 167 | 194 | 201 | 26,212 |

Next useful check for unattended operation is to repeat on a new release and inspect changes in counts, names, memory and elapsed time. Keeping this job opt-in avoids touching monthly v1 releases or creating a new dependency for clients.

## Disk experiment

The builder releases temporary posting runs in 32 MiB pieces as it merges them. On a local 3.2 million-row sample with 19,559,858 postings in four runs, sampled peak work plus output dropped from 1,887,782,632 to 1,408,103,688 bytes. Elapsed time was 18.57 and 18.62 seconds. All 13 build-only files matched byte for byte. This measurement excludes input. A 1.45 million-row base-only build also matched byte for byte but saw no space savings, since the fuzzy index dominated.

## Repeating a trial

The workflow lives only on the experiment branch. Put one of these lines in the push tip's commit message on that branch.

- `World trial: all` runs the independent jobs.
- `World trial: base streets` runs just the named parts. `divisions`, `places-0` through `places-7` and `buildings-0` through `buildings-7` are also valid.
- `World trial: combined` uses one runner for the whole forward build.

The separate [regional trial](https://github.com/brad-richardson/overture-geocoder/actions/runs/52874042114) built 5,581,538 records with house numbers and postcodes and passed nine known-answer checks and 21 route checks. [Local Worker CI](https://github.com/brad-richardson/overture-geocoder/actions/runs/52874042099) passed 21 route checks with an empty simulated bucket. These runs say nothing about production latency.
