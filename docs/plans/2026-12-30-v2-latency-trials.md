# V2 latency experiments on world index v10

2026-12-30, based on v2/local-iteration at 2d75d93. Production v1 and the
shared prototype stayed unchanged. The private trial Worker and its sample
objects were removed after the experiment.

**Run the independent table reads together.** This saved 260 ms at the
median in 20 paired reloads and needs no new files or services. For
typeahead, the strongest result came from combining pre-packed prefix
lists with record reads from Durable Objects. Validate object size, cost
and contention before copying a world index.

## Query times

Times in milliseconds from X-Query-Ms, excluding table loads and the client
connection. Each cell gives the median and p95 (nearest rank). All modes
ran in the same WASM binary with the parallel table loader. The control
used the existing R2 retrieval path. Each case used limit 5.

| Queries | Cases | Control | Record objects | Prefix bundles | Both |
|---|---:|---:|---:|---:|---:|
| Popular typeahead | 36 | 777 / 1,565 | 355 / 803 | 118 / 1,176 | 139.5 / 476 |
| Division typeahead | 36 | 847.5 / 2,482 | 313 / 799 | 627.5 / 3,007 | 249.5 / 755 |
| All typeahead | 72 | 795.5 / 2,014 | 328 / 799 | 443.5 / 2,306 | 198.5 / 693 |
| Completed places | 36 | 834.5 / 3,411 | 395 / 2,050 | — | — |
| Addresses | 36 | 781.5 / 2,015 | 677.5 / 1,680 | — | — |
| Full sample | 144 | 801.5 / 2,482 | 417.5 / 1,037 | — | — |

- Combined typeahead was faster on 72 of 72 queries. Client times including
  network and table loads went from 823.5 / 2,032 to 230.5 / 748 ms. These
  measurements exclude keystroke debounce. The trial met the proposed
  250 / 800 ms goal for this typeahead mix. Prefix bundles alone had a
  worse p95 across typeahead and uneven coverage on division names.
- Record objects won 127 of 144 pairs. Mean R2 requests fell from 9.61 to
  2.99 with 2.81 new object calls per query. Excluding whole pairs with
  a table wait or lookup fallback left 133 pairs, with query medians
  of 797 and 398 ms. Five control queries and three record-object queries
  had fallback. Two of the latter timed out on the new object at 400 ms.
- The slowest address went from 3,886 to 4,721 ms. After the record
  timeout it made 37 R2 record requests, 31 posting requests and 12
  number requests across the query. A separate timeout policy for record
  objects would keep their failures from disabling the dictionary. For
  addresses, examine the postings and number blocks that stay on R2.
- Every one of the 432 responses matched the original local server's
  features, including order and scores. The first preflight returned
  HTTP 500 because the wrapper called the Worker class as a plain handler.
  Instantiating the generated entrypoint fixed it before timing started.

## How it was measured

All live requests entered through Boston. The sample was generated in
Python with random.Random(302), drawing 36 without replacement from each
of these groups in order. The popular group concatenated typeahead-fair
v1 and v2. The others were typeahead-part-typed-400, forward-eval v2 and
address-eval v1. Only the first two groups used autocomplete. All 36 queries from
typeahead-part-typed-400 target divisions. This sample gives limited
evidence about business and street autocomplete in Explore. Each query ran in all applicable
modes. Order rotated by case number within each group. The shuffled
case order used seed 303 and two clients. Worker block and edge caches
were disabled with cache=0. Cloudflare can still reuse storage internally.
All timings include slow calls, including fallback. Small groups make p95
particularly sensitive to outliers. The measurements cover forward
queries only.

**Record objects.** The server grouped requests for record blocks by
quarter of the 28,404,340,647 byte records file and sent one call per
quarter per step, in parallel. Each SQLite object returned exact blocks
by offset, with R2 available if a read failed. The trial loaded 1,053
distinct blocks (12.7 MB) from the unmodified baseline traces. This
measures the round trips with known coverage. It does not demonstrate
full-scale SQLite read speed, capacity with page overhead, regional
latency, concurrent load or monthly cost. The 28.4 GB copy alone would
be about 7.1 GB per object before overhead.

**Prefix bundles.** A fifth object held 34 bundles for sampled three-letter
prefixes. Each returned the same 256 posting entries and their full record
lines in one response. The usual candidate verification, ranking and
block budgets still applied. Missing records took the regular path.
All 4,171 world bundles built locally totalled 332,270,708 bytes, including
duplicate rows. Median bundle size was 66,835 bytes, p95 153,477 and
maximum 421,869. Build the offset directory per index version before
generalising the experiment. The test used fixed v10 layout boundaries.

**Local checks.** The original and experimental local servers returned
identical features for all 6,737 cases across the three typeahead sets
(limit 5) and the seven sets in scripts/proto_compare_answers.py (limit 10).
With dictionary lookup available, the bundles alone eliminated the need
for any posting, record or number reads from R2 in 282 of the 497 popular
typeahead cases and 37 of the 400 division queries.

## Table loading

The original loader read the metadata, six primary files, five size
checks, three derived files and two optional indexes in successive
groups. Once metadata and layout are resolved the remaining requests
are independent. The new loader launches them together.

We alternated the original and parallel loaders on 20 pairs of forced
reloads (fresh=1, cache=0, Paris, autocomplete off, limit 1).
X-Tables-Ms fell from 420 / 460 to 160 / 200 ms, winning every pair.
All 40 answers matched. These are table reloads on an existing Worker,
not measurements of a new isolate or a sleeping lookup object. Worker
linear memory peaked at 45 MB during these tests. The local allocator
reported 38.9 MB peak before and 42.9 MB after, with 36.7 MB retained
in either case.
