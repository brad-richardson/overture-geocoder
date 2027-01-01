# V2 suggestions from immutable files

Local trial on 2027-01-01. No deployment or planet rebuild. See the [API guide](../api/README.md) and [OpenAPI 3.1 definition](../api/openapi.yaml).

## Operator choices

Keep the full postings for submit. Add suggestions to a fresh, unpublished experimental index with `proto-suggest INDEX` after indexing, or set `WITH_SUGGEST=1` in the regional build script or local integrated build. It reads the existing plain or Snappy records and writes `suggest.bin`, `suggest.idx` and a `suggestions: prefix-v1` marker in meta.json. Publish all three together under a new immutable prefix. Roll back by restoring the previous prefix. Old indexes retain their existing autocomplete path. The separate hosted workflow matrix has not been enabled for this experiment.

Each leaf holds 256 normalized names and display records. A prefix spanning multiple leaves gets its own short summary (up to 64 divisions, 96 streets, 64 POIs). The sorted directory in memory maps the prefix to a single compressed range. The result requires no record hydration. The first request in a new Worker still loads the shared search tables and the directory. Suggestions apply layer, division subtype and hard point bounds before ranking inside the page. A common prefix can lose a locally relevant candidate before these filters run. A miss stays empty until the client changes the text or submits.

The trial keeps primary division names, aliases for prominent divisions (score 200+ or country, dependency or region), roads scoring at least 150 and POIs scoring at least 140. Individual entries over the size limit are omitted. These scores come from the existing projections, including road class and segment counts. They are not traffic data. In particular, addresses, minor roads, postcodes and buildings remain available on submit with `autocomplete=false`.

The V2 Wrangler configuration has no lookup object binding. Full searches also use R2 when deployed with this configuration. Their previous hosted timings include the old lookup binding and need remeasurement. The optional lookup client remains dormant without that binding. Omit `PROTOTYPE_DIAGNOSTICS` for a public Worker and retain the rate limiter. The repository's comparison profile explicitly enables the UI and diagnostic routes. Use `--diagnostics 0` for the corresponding local route restrictions. Review attribution against all source datasets on each release.

## What was measured

The reference was the existing mixed-release V10 index at 8618190. The alternate used its full search files plus a **sample** of suggestions. Existing names.bin supplied 294,239 prominent division name rows including aliases. From V10 records we drew 1,886 groups of 4,096 consecutive records, including 384 randomly chosen groups (seed 42) and geographic windows around 14 cities. These supplied 6,016,793 POI rows, 548,861 streets and 76,026 additional divisions. The sample has fewer competitors than a world index and incomplete geographic coverage.

A narrow cut (roads 180+, POIs 200+, prominent divisions) missed all secondary roads in the test. Broadening the cut brought them back. The prominent-only input also found only two exact IDs among the 400 ordinary division prefixes, versus 177 from the full index. Most small settlements were absent. Including primary names below score 200 added 75,162 sampled entries and 12.1 MB. We kept that change. The full directory and data for 518,397 entries used 222,753 and 87,511,708 bytes. Building took 3.15 seconds locally with 1.30 GB of input and roughly 1.45 GiB peak resident memory including mapped pages. The current builder holds selected rows in memory while sorting. Measure runner memory and disk before enabling this in a world build.

### Retrieval quality

Both stored fair suites together made 497 prefix requests with limit ten. See `scripts/proto_run_fair_typeahead.py`. The reference used 8,840 logical reads (median 13, p95 38). Suggestions used 497 (median and p95 one). Top-five results follow the existing geographic and name checks.

| Target | Reference | Suggestions |
| --- | ---: | ---: |
| Towns and countries | 275/317 | 277/317 |
| Landmarks | 39/140 | 19/140 |
| Airports | 23/40 | 3/40 |

The last two groups compare global coverage against regional POI coverage. They cannot isolate the loss from ranking. For a complementary test, draw 400 lower-prominence divisions actually present in the regional input (sorted IDs and names with at least six characters and an alphabetic first character, seed 302). With six characters, no bias and limit five the full index returned 125 exact IDs and the sample returned 286. Expect tougher competition at scale.

Run `python3 scripts/proto_suggest_checks.py ROWS.tsv http://127.0.0.1:8798` on the same input before and after tiering. It uses the target coordinate and explicit layer to isolate prefix retrieval. These are favorable conditions. Each cell counts exact target IDs in the top five out of 100. Shorter names are included whole in the ten-character test.

| Source score | Full, six | Tiered, six | Full, up to ten | Tiered, up to ten |
| --- | ---: | ---: | ---: | ---: |
| Roads 180+ | 100 | 86 | 100 | 96 |
| Roads 150–179 | 99 | 80 | 100 | 97 |
| Roads below 150 | 97 | 0 | 100 | 0 |
| POIs 200+ | 98 | 95 | 99 | 100 |
| POIs 140–199 | 96 | 74 | 99 | 88 |

Common first words like Avenida or Boulevard often need a few more letters. Each tiered query used one range read. Median reads for the full six-character queries were 9–11 across groups. Logical reads can be cached or merged. They do not equal billed operations.

### Submitted misses and API checks

Query-local reuse of typo candidates and rejection of impossible dictionary blocks preserved all 1,690 frozen address ranks while reducing logical reads from 52,913 to 50,440. For every ninth address-eval case we compared unfiltered, address-only, local, Boston and deliberately empty boxes. All 500 feature arrays were unchanged. The 100 empty boxes fell from 25,546 to 16,526 reads, while rounds rose from 1,108 to 1,163. There is no demonstrated wall-time improvement for those misses.

The local Wasm Worker with simulated R2 and no Durable Object passed 41 public route checks, 38 diagnostic checks and 38 empty-bucket checks. Rate limiting returned JSON 429 with Retry-After. A first cap of 16 normalized terms rejected a Japanese address. The revised 24-term and 200-character limits accepted all 1,690 address fixtures. Multi-region latency, actual cost, production traffic and autonomous publication remain untested.

### Local Worker timing

Replayed the December 30 sample of 36 popular and 36 ordinary prefixes (seed 302, limit five) against a compiled Worker under Wrangler with six concurrent requests. Local R2 held real V10 search tables, the sampled suggestion files, and placeholders for the large data files used only for size checks. The fixture supports suggestions only. After exhausting the one-minute allowance by running the smoke suite immediately beforehand, the isolated rerun passed 72/72 with no lookup binding. Median logical payload was 20,757 bytes, p95 24,653. Local client median was 41.5 ms and p95 221 ms including startup. The sparse sample returned nonempty results for 33 popular and 10 ordinary prefixes.

For context, the archived December 30 baseline traces from Boston recorded 977 individual R2 reads of 8–32 KiB with median 248 ms and p95 789 ms. These are individual storage times from a different test. Neither result measures hosted latency for this implementation. Next compare a matched regional corpus, cold and warm, including searches with few or no candidates and a submitted control on the bucket-only profile.
