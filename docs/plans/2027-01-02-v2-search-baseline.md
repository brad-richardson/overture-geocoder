# V2 search cost and service baseline

## Where empty searches spend reads

On the local V10 snapshot, a trace of the Serbian address in
`address-eval-cases-v1.json` (zero-based case 754) reached 15 logical
reads before strict matching, 22 after strict, 73 after the first typo
pass and 371 after fuzzy lookup. Dictionary blocks accounted for 250.
Two terms can share a deletion key even if they are two edits apart.

The reader keeps the same shortlist of dictionary blocks, then checks
each block's sorted bounds against possible one-edit spellings. An indexed
spelling also needs a matching signature in that block for an eligible
layer. The existing dictionary and verifier still decide matches. Keep
broad Unicode ranges when the next character would take more than 65
trials. Check 3- and 25-character neighbors even though they have no typo
row. No file layout, storage binding, timeout or ranking change is needed.

## Local comparison with ba22341

Use the same local V10 world snapshot for both readers. It has older
address data than the hosted December candidate. Compare complete
ordered feature arrays up to limit ten. A query that returns nothing
may reflect a data gap or a retrieval failure.

| Submitted search sample | Queries | Reads before | Bounds alone | Bounds and signatures |
| --- | ---: | ---: | ---: | ---: |
| All successful requests | 6,358 | 189,164 | 185,026 | 180,879 |
| Empty responses | 64 | 5,107 | 4,737 | 4,450 |
| Empty responses above 70 reads before | 24 | 4,412 | 4,042 | 3,755 |

These are overlapping groups from the [landmark replay](2027-01-02-v2-landmarks.md)
with query text and limit alone. Four invalid requests stayed HTTP 400.
No ordered feature array changed. Reads fell on 22 empty responses and
224 nonempty ones, with no increases.

Separately run `scripts/proto_compare_answers.py run before` and
`run after` against each local server and `cmp before after` on the
results. This includes the seven suites' per-case parameters and proximity.
All 5,840 answers matched. Reads fell from 149,866 to 147,158 across
83 improved cases. No suite's p95 reads changed. Do not add the two
replays together because they overlap.

## Hosted comparison

Version previews 7b74dcfb and 94597126 used the same pinned world index
`candidates/2026-12-16.0.53206439294.1/`. Ten serial requests per
version through BOS, January 2 at 04:38:00–04:39:30 and 04:39:31–04:40:52
UTC. No edge hits. All ten ordered top tens agreed. No retries by the
client, 429s, 503s or platform exceptions. Times are individual
observations, sensitive to cache state and storage latency.

| Query | Logical reads before → after | Client seconds before → after |
| --- | ---: | ---: |
| Bačka Topola, empty | 369 → 251 | 12.03 → 10.84 |
| Westerville, empty | 344 → 304 | 15.82 → 13.70 |
| São Paulo, correct house first | 418 → 341 | 16.34 → 13.90 |
| Maldonado, street | 356 → 278 | 14.71 → 12.45 |
| West Island, address | 217 → 188 | 8.90 → 8.65 |
| Scarborough, division | 290 → 234 | 14.95 → 13.57 |
| Four strict controls combined | 114 → 114 | 7.27 → 7.52 |

Worker range attempts from Analytics Engine fell from 455 to 385 on
the two misses and 1,500 to 1,304 overall. The new preview also loaded
tables (54 other operations versus zero). Range counts include storage
retries. CPU p50 was 120 → 105 ms and p99 253 → 601 ms per Cloudflare
Workers analytics. With ten observations and different cold starts, the
tails cannot isolate the CPU effect. Bucket GraphQL counts did not
reconcile in these short windows. Use a longer window for billing checks.

## Service checks

Run the [manual baseline](../v2/monitoring.md#measure-first-and-repeat-passes)
on the experimental hostname for cache behavior. A preview lacks the
custom domain's edge cache. On 94597126 through BOS the first and repeat
medians in milliseconds were 259 / 199 for autocomplete, 1,737 / 1,072
for reverse, 1,591 / 928 for ordinary text, 2,571 / 946 for two addresses
and 11,699 / 11,424 for the two misses. The single long address took
12,916 / 13,248. All 44 fixture requests passed.

On local Wrangler with the compiled Worker and a fixture bucket, delay
every range GET for 24.5 seconds on eight concurrent searches. A ninth
returned 503 search_busy in 10 ms. All eight ended in 503 search_timeout
after 20.01–20.04 seconds with Retry-After 1. A fresh search succeeded in
20 ms. The local Worker route smoke also exercised both independent 429
quotas. Keep forced throttling and storage failures off the shared service.
