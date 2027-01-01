# V2 missing house numbers and Worker memory

Two changes can ship independently. The reader works against the current
index. Corrected US street grouping requires a new V2 index. Neither changes
the file format, response contract or V1.

## Why four missing numbers were expensive

On the verified [2026-12-16.0 candidate](https://github.com/brad-richardson/overture-geocoder/actions/runs/53124746993),
five queries from `missing-house-number-cases-v1.json` cost 1,663 logical
reads. Only 127 were spent through the strict pass. The desired result is
the correct street in the right town, without an invented house number.
All five missed that target on this world index.

The exporter treated the last administrative level as a city even when the
only level was a state code. For US rows with one two-letter uppercase
level and a nonblank postal city, use that code as region and the postal
city as city. Keep the locality when a source supplies a town as well as
a state. The same region expression drives run boundaries and output.

| Case (zero based) | World reads before | Regional reads before → after | Regional street rank before → after |
|---|---:|---:|---:|
| 2 Parker, AZ | 436 | 61 → 18 | 3 → 1 |
| 3 London, KY | 514 | 90 → 19 | absent → 1 |
| 6 Westerville, OH | 329 | 80 → 80 | 1 → 1 |
| 8 Selma, AL | 178 | 40 → 15 | absent → 1 |
| 9 Columbus Grove, OH | 206 | 79 → 19 | absent → 1 |

The four corrected cases finish in the strict pass. The regional index
has fewer competing candidates and shorter posting lists. Its 270 → 71
reads across those four cases measure the direction of the effect. The
world cost after rebuilding remains unknown. In particular the regional
Westerville success already occurred before the fix.

### Regional check

Take US addresses from the release within 0.04° on each axis of the five
fixture coordinates. Of 45,180 rows, 44,990 had both street and number.
Build both versions with DuckDB 2.0.1, 10,000-row export runs, number block
extents, division stamping, split search, Snappy records and reverse. Add
the same 80,465 non-address, non-postcode records within 0.14° from the local
world index and use its global area directory for both. Use the fixture scorer
in `scripts/proto_forward_checks.py` with ten submitted results.

For each of the 6,867 changed rows, search for number and street followed
by the indicated locality. Score the exact source ID first. These are
per-row counts, so units sharing a written address can share a query.

| Locality | First before → after | Logical reads before → after |
|---|---:|---:|
| Postal city | 6,179 → 6,799 | 312,544 → 103,559 |
| State alone | 6,798 → 6,798 | 101,597 → 101,773 |

No previous first-place ID was lost in either comparison. Reverse at
each source point with layer address, radius 0.1 km and limit 1 returned
the same ID before and after in every case. Both runs matched 6,865 source
IDs. The two others shared exact coordinates with the returned ID.
This deliberately targeted sample cannot estimate national prevalence.

Substituting postal city for a named township was a separate rejected
trial. It cut Westerville to 13 reads, but in a sample of 400 affected
addresses, first-place township matches fell from 395 to 363 while postal
city matches rose from 366 to 395. Supporting both names requires an alias.
Keep the administrative name until both queries work.

## Reader trials

The reader now walks each geographic ring from bounds and keeps one
vector of postings with a set of loaded chunk numbers. It still widens
until the existing match or chunk limit and retains entries other readings
can use. Reverse requests arriving together share a single sparse directory
load. Each waiting request uses its own timer. A cross-request async mutex
returned three HTTP 500s in a four-request cold burst and was discarded.

On the local world snapshot, `scripts/proto_compare_answers.py` found
identical ordered features and reads for all 5,840 queries across seven
suites. Cutting typo search short when another list looked exhaustive
changed seven answers. Restricting that shortcut to numbered readings in
the first typo pass saved just four reads across the five hosted misses.
Neither shortcut is included.

For hosted replays use version previews pinned to
`candidates/2026-12-16.0.53124746993.1/`. The previews have no edge cache.
Compare the complete ordered feature arrays for 32 suggestions, one
initial search, 18 reverse addresses, 24 forward addresses, 15 landmarks,
60 numbered streets, 12 missing numbers and 10 repeated suggestions.
Memory is the high-water mark of Wasm linear memory observed in response
headers, excluding the JS heap. Latency is client wall time from one run
through Boston and varies between runs.

| Reader | Peak MiB | Search R2 requests | Median | p95 | Longest |
|---|---:|---:|---:|---:|---:|
| 34d583a, 16 MiB cache | 110 | 3,334 | 1.29 s | 5.18 s | 18.23 s |
| Trial with 8 MiB cache | 88 | 3,402 | 1.29 s | 5.51 s | 17.97 s |
| 929e9f3, 16 MiB cache | 101 | 3,331 | 1.29 s | 5.31 s | 18.16 s |

All three sequential runs completed 172/172, with identical features and
5,634 logical reads. The R2 column sums the 112 search responses that
report wire requests. The smaller cache cost 68 additional requests here.
Keep the 16 MiB cache. There is no clear latency gain on the existing
index. The source-data fix still needs a world rebuild to measure that.

In a separate HTTP/2 replay, the four concurrent cold reverse queries
used 18 → 8 MiB. The mixed workload included eight simultaneous requests,
then two pairs of expensive misses. The first pair peaked at 117 → 108 MiB
and the second at 121 → 110 MiB. All 22 calls in this sequence succeeded
with matching result counts and first IDs. This is a small concurrency
sample. More simultaneous expensive queries and edge cache writes may
still push memory higher.

At the next V2 verification build compare the five case ranks, pass reads,
numbered address quality and reverse IDs. Then replay on the new index
with the same reader, measuring cache-off previews separately from the
edge-enabled hostname.
