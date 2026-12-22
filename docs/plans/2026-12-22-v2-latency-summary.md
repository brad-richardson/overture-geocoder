# v2 prototype latency: one night's work, start to now

Date: 2026-12-22. Prototype Worker `geocoder-v2-proto` (also on
`geocoder-v2.bradr.dev`) and `geocoder-v2-lookup`. All times are measured
inside the Worker on the same 400 queries (100 from each accuracy set, fixed
seed) from the Boston data centre. A client adds about 35 to 45 ms.

## Start to now

"First-time" means nothing cached anywhere. Runs were hours apart and R2
answers faster for ranges it served recently, so rows from different runs are
not exactly comparable; the "same run" column gives the baseline measured in
rotation with that row, where there was one.

| Step | p50 | p95 | p99 | R2 requests per query | Baseline in the same run (p50 / p95) | Cost per million queries |
|------|-----|-----|-----|-----------------------|--------------------------------------|--------------------------|
| First Worker version, reads one after another | 1646 | 5794 | 17678 | 23.2 | | $8.9 |
| Independent reads sent together | 937 | 2975 | 5779 | 25.1 | | $9.5 |
| Short lists inline, skip tables in memory, area filter | 1006 | 2753 | 5018 | 20.8 | | $8.0 |
| Neighbouring reads share a request | 563 | 1728 | 2944 | 17.6 | 593 / 2043 | $6.8 |
| Lookup object for dictionary, typo and area files | 593 | 1834 | 2795 | 10.7 | 661 / 2076 | $4.6 |
| House-number pointers, read-ahead after the strict pass (now) | 467 | 1669 | 2620 | 10.8 | 490 / 1790 | $4.7 |
| Now, query repeated (data centre cache) | 14 | 36 | 90 | 0 | 712 / 2043 | $0.5 |

Tried and dropped because they did not help: sending slow reads twice;
holding our own six-connection queue; read-ahead in the strict pass.

Cost per million queries is at list price with no allowance: Worker request
$0.30 and CPU about $0.20 (median 7 ms), R2 reads $0.36 per million, calls to
the lookup object $0.15 per million (1.8 per query) and its rows read (under
$0.03). Storage is separate: 78 GB in R2, about $1.17 a month, and 7.06 GB in
the object, about $0.41 a month.

Accuracy is unchanged at every step (rank-1, Worker and local): addresses
97.7%, feature-in-place 94.8%, divisions 94.9%, places 88.4%.

## Changes 1 and 2 on their own

Same 400 queries plus 100 typo-style queries, four variants in rotation,
nothing cached. Answers identical in every variant.

| Queries | Variant | p50 | p95 | p99 | Mean | KB read per query |
|---------|---------|-----|-----|-----|------|-------------------|
| 400 | baseline | 490 | 1790 | 2592 | 650 | 393 |
| 400 | pointers | 479 | 1677 | 2530 | 612 | 397 |
| 400 | read-ahead after strict | 489 | 1575 | 2507 | 631 | 393 |
| 400 | both | 467 | 1669 | 2620 | 618 | 398 |
| 100 address queries (of the 400) | baseline | 539 | 1043 | 4803 | 635 | 404 |
| 100 address queries | pointers | 453 | 833 | 2621 | 499 | 420 |
| 100 typo-style | baseline | 1156 | 2486 | 2861 | 1214 | 1164 |
| 100 typo-style | read-ahead after strict | 946 | 1990 | 3067 | 1047 | 1165 |
| 100 typo-style | both | 931 | 2036 | 3078 | 998 | 1165 |

- **Change 1 (first batch of records).** Reading ahead in every pass was a
  loss on ordinary queries: at 20 finalists the mean went from 699 to 722 ms
  and 18 KB more was read per query; at 40, 767 ms and 55 KB more. The larger
  first round costs more than the rounds it saves. Restricted to the passes
  after a strict pass that found nothing, it costs no extra bytes on ordinary
  queries and makes typo-style queries 14 to 18% faster on average. That
  version is now the default.
- **Change 2 (house-number pointers).** Address queries are 21% faster on
  average (median 539 to 453 ms) for 16 KB more per address query; other
  queries are unaffected. Now the default.

## Where a first-time query's time goes now

Mean 618 ms over the 400 queries:

| Share | Per query | Spent on |
|-------|-----------|----------|
| 53% | 325 ms | Reading records from R2 |
| 36% | 220 ms | Reading postings from R2 |
| 8% | 47 ms | Calls to the lookup object |
| 4% | 26 ms | Reading house numbers from R2 |

CPU is about 7 ms per query and is not a factor.

73% of queries finish in three rounds or fewer (median 430 ms for three, 199
ms for two). The slow tail is the 14% that need five or more rounds, because
the strict pass found nothing and wider passes followed: median 961 ms at
five rounds, about 1.5 s at six to eight.

## The floor for this design

With postings and records in R2, a query needs at least one call to the
lookup object (26 ms median) and two R2 rounds (one request takes 160 to 170
ms at the median, 280 to 360 ms at the 90th percentile, 600 to 800 ms at the
99th, and a round waits for its slowest request).

- **p50: about 400 to 450 ms.** Today it is 467 to 490 ms. There is little
  left to gain at the median without taking postings or records out of R2.
- **p95: about 1.0 s, p99: about 1.3 to 1.5 s**, if every query were answered
  in a single pass. Today they are about 1.7 s and 2.6 s. The gap is the
  queries that need wider passes, not slow storage.

So from here only the tail can still move, and only by making hard queries
take fewer passes (change 3 in `2026-12-22-v2-records-round-plan.md`, or
starting the wider passes' lookups while the strict pass is still running).
If about 3 seconds is acceptable for the slowest queries, the prototype is
already there for first-time queries (p99 2.5 to 2.6 s) and far under it for
repeats.

## Added later the same day: names of countries, regions and large towns

A query that is just such a name was no faster than any other: 418 names
(all country names, the 200 most prominent cities), first time, p50 579 ms,
p95 1083 ms, 6.7 R2 requests. With the name table in the lookup object:

| | p50 | p95 | p99 | R2 requests |
|---|---|---|---|---|
| Before | 579 | 1083 | 1777 | 6.7 |
| With the name table | 29 | 36 | 58 | 0 |

Same top answer for every name. Details and cost in
`2026-12-22-v2-lookup-object.md`. The ranking changes of the same day are in
`2026-12-22-v2-places-misses.md`; their effect on the 400-query latency sample
was not re-measured.
