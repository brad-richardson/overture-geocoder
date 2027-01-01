# World forward search with house numbers on Actions

The [first integrated run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53025492843)
at `09ce055` completed on a single standard Ubuntu runner with four cores,
15 GiB RAM and about 85 GiB free disk at the start of address processing.
The release check ran as a separate small job. All search data came from
public Overture 2026-12-16.0. No local build products or external staging
store were used. The disposable index was queried on the runner and discarded.
The production geocoder, experiment deployment and monthly workflow are unchanged.

## What was built

* Read all 475,287,173 address points in 64 files. The source count of
  434,171,816 points with both street and number matched the encoder exactly.
  The [coverage audit](2026-12-31-v2-address-coverage.md) accounts for the
  remaining 41,115,357. The [all-points reverse run](2026-12-31-v2-world-addresses.md)
  includes them. No reverse files were built here.
* Stream sorted runs to the number encoder. Stamp each address street with
  its containing divisions. A street here means a block of numbers grouped
  by the export, so multiple blocks can refer to the same real road. Carry
  the original block pointer through stamping to avoid recovering it from
  similar names and coordinates. All 17,107,638 blocks survived the join.
  Of those, 10,817,727 linked to a same-name road within 5 km and 13,902,332
  had postcodes. A road link is optional.
* Add 2,633,862 postcode records. The [earlier combined build](2026-12-31-v2-world-trial.md)
  contributed the design for processing divisions, streets, base features,
  buildings and places on one runner. Rebuild all those themes from scratch
  here. Building names can enrich places. The older prototype's separate
  base-to-place alias enrichment is still omitted.
* Index 155,460,479 rows in one global build with zero skipped. The
  135,718,979 non-address rows, address street blocks and postcode rows
  add up to that total. Individual house numbers live inside the blocks.
  The index has 36,176,056 terms and 1,110,688,478 postings.
* To limit disk use during the merge, compress the 13,625,701,514-byte
  number file into 256 MiB pieces (11,233,538,767 bytes compressed).
  Restore one piece at a time and verify SHA-256 before building the name
  and pointer tables. The final index occupied 83,037,624,989 bytes
  (77.33 GiB). The builder's temporary files peaked at 45.52 GB and were
  released progressively.

## Capacity

The [repeat on a fresh runner](https://github.com/brad-richardson/overture-geocoder/actions/runs/53046774926)
at `502ff77` added an automatic encoder count check, source ID comparison
and diagnostic queries. Both runs agreed on all logged coverage counts,
address file listing digest, index size, benchmark scores and per-country
sample scores. The first run's encoder count was checked in the logs. We
did not compare the two indexes byte for byte.

| Measurement | First run | Repeat |
|---|---:|---:|
| Runner time | 2h40m37s | 2h06m23s |
| Fetch addresses | 640 s | 294 s |
| Sample, sort, encode and compress | 988 s | 1,018 s |
| Divisions | 327 s | 302 s |
| Roads | 1,225 s | 876 s |
| Stamp and join addresses | 364 s | 353 s |
| Base | 498 s | 300 s |
| Buildings | 1,245 s | 630 s |
| Places | 1,981 s | 1,923 s |
| Build index, restore numbers and build side tables | 2,276 s | 1,820 s |
| Query checks | 28 s | 26 s |
| Minimum disk free | 6,400 MiB | 10,182 MiB |
| Minimum host MemAvailable | 7,985 MiB | 7,717 MiB |
| Maximum host swap used | 2,105 MiB | 2,357 MiB |

The disk and host memory figures are sampled every two seconds. Runner
time includes setup, tool compilation and cleanup. Build feasibility on
these runners depends on free space. A runner image change or data growth
could consume the remaining margin. This run did not measure uploading,
deployment, remote read latency, or updating a live index.

## Search on addresses from this release

Sample from the raw inputs independently of the index. Keep addresses
with both fields, a locality and a country code, selecting by DuckDB
`hash(id) % 20000 = 0` with a cap of 50 per country ordered by hash
then ID. Use the last address level or fall back to postal city.
Submit `street number, locality, country code` to `/v2/search`, with no
unit, postcode or location hint and autocomplete off. This is a diagnostic
of how well source strings round-trip, with uneven country sampling.
It does not estimate the success rate for real traffic.

| Metric | First | In first ten |
|---|---:|---:|
| Original address ID | 1,104 / 1,541 (71.6%) | 1,111 / 1,541 (72.1%) |
| Any address within 50 m | 1,306 / 1,541 (84.8%) | 1,313 / 1,541 (85.2%) |

Only seven more queries found their original ID by looking deeper in
the top ten. A nearby result may be a different unit or the wrong house.
See [results for all 38 sampled country codes](../../benchmarks/2026-12-31-integrated-sample.csv).

The repeat separated targets that have a unit in the source. When the
query omitted it, only 40 of 242 such queries got the original ID first,
but 202 got an address within 50 m. For points without a unit, 1,064 of
1,299 got the original ID and 1,104 got an address within 50 m. A street
and number may describe multiple units at the same location.

The three weakest country samples accounted for 140 of 235 failures
to return an address within 50 m at rank one. As a diagnostic, concatenate
the alphanumeric parts of the source house number and put it before the
street. Keep the same town and country. Score this separately because it
uses field boundaries that the text parser has to infer.

| Country | Within 50 m first, original | Within 50 m first, rewritten | Exact ID first, rewritten |
|---|---:|---:|---:|
| Colombia | 1 / 50 | 50 / 50 | 49 / 50 |
| Slovakia | 0 / 42 | 42 / 42 | 42 / 42 |
| Taiwan | 1 / 50 | 1 / 50 | 0 / 50 |

This points to a parsing problem for Colombia and Slovakia. An independent
check on the older v10 index using July source points also went from
1/50 to 50/50 for Colombia and 0/23 to 23/23 for Slovakia. That sample
had space-separated number components in Colombia and slash-separated
ones in Slovakia. Taiwan requires separate investigation. No rewrite is
enabled in the search engine.

## Frozen benchmark cases

These queries use `/v2/forward` with autocomplete off and retain any
case-specific hint. Both builds used the same scoring code. For comparison
I replayed the cases against the older local v10 index, which uses July
addresses, November streets and other December inputs. Varying inputs
and build differences prevent attributing a score change to one cause.

| Suite | Cases | v10 first | Integrated first | Integrated top ten | v10 reads p50 / p95 | Integrated reads p50 / p95 |
|---|---:|---:|---:|---:|---:|---:|
| Address evaluation | 900 | 871 | 863 | 867 | 25 / 45 | 25 / 46 |
| Written variants | 397 | 382 | 335 | 336 | 23 / 53 | 23 / 52 |
| Numbered streets | 293 | 290 | 271 | 272 | 41 / 66 | 43 / 600 |
| Missing house number | 100 | 94 | 89 | 93 | 24 / 40 | 25 / 300 |

Address evaluation and missing-house-number checks require the expected
feature type, name match under semantic scoring and location tolerance.
The latter asks for a street when a requested house is unavailable.
Written variants use the existing ID or nearby house-number test, including
a separate UK street rule. Numbered streets compare the folded house number,
street words and location. The scores are reported for comparison. CI gates
the nine known answers, not a minimum benchmark score.

The [country results](../../benchmarks/2026-12-31-integrated-benchmarks.csv)
show where to investigate next.

* Written variants lost 47 net first hits. Japan went from 36/40 to 2/40,
  Italy from 39/40 to 32/40 and the Netherlands from 40/40 to 33/40.
  Mexico gained one. Of 357 address targets, 237 still had the same ID
  among December's eligible source rows and 230 of those scored first.
  Of 120 without that match, 68 scored first. The other 40 cases are UK
  streets. The written score accepts exact IDs, so check the Japanese
  fallback scorer against actual locations and rendered house numbers
  before interpreting all 34 losses as wrong locations.
* The 19 net numbered-street losses were in the US. Among 184 cases
  retaining the same eligible source ID, 182 were correct first and
  one cost at least 100 reads. Among the other 109, 89 were correct first
  and 33 cost at least 100 reads. Overture [address IDs can change](https://docs.overturemaps.org/guides/addresses/).
  An unmatched ID does not establish that the address disappeared.
* Those 34 expensive numbered-street queries used 21,779 logical reads.
  Dictionary, posting chunk and fuzzy lookups accounted for 72.1% of
  them. Number blocks accounted for 3.8%. For missing house numbers,
  all five queries costing at least 100 reads were in the US. The next
  performance experiment should trace fallback passes on misses. These
  counts do not measure Worker wall time or billable network requests.

All nine known-answer checks passed, including an Amsterdam address queried
by street and city, street and postcode, and postcode and number. The
322 submitted name queries scored 167 first and 201 in the first ten,
the same totals as the previous combined run without addresses.

## Repeat

On `v2/local-iteration`, include a line `World trial: integrated` in the
push tip's commit message. The [isolated workflow](../../.github/workflows/v2-world-trial.yml)
selects the release and runs the build and checks. The job logs contain
aggregate sample counts, stage timings, pressure measurements and query
results. Run this profile independently of the reverse and audit profiles.
