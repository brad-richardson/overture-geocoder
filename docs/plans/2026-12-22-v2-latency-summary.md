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

## Typeahead on, a bare name (added 2026-12-22, late morning)

The API's default is typeahead on (`autocomplete` not sent). The name table
is not used then ("Tama" may be the start of "Tamale"; using it lost four
division cases), so a bare big name went the long way: 2 to 4 s, up to 40
requests.

**Why the record reads came in rounds.** Not a Cloudflare limit, and no
reads queued (`X-Wire: queued=0`). Our own loop: candidates are checked
against their records a few at a time, best first, and the next few are
read only if the list is not yet full. That is right when most candidates
pass. Here almost none did: a word being typed was looked up by its first
three letters only, so "mozambique" fetched Moselle, Maputo, then forty
Mozart museums, six at a time, each round waiting for the one before, to
find one country.

**What changed (level 1, the default now).** The dictionary is sorted, so
the words that begin with what was typed sit side by side in it, and it is
in the lookup object. Their lists say which candidates have such a word;
the rest are not read. The candidates and their order are as before, so
the answers are too: all four sets unchanged case for case (97.7 / 95.0 /
96.3 / 89.2, looked-at and held-out).

Live Worker, nothing remembered (`cache=0`), 239 names of countries and
large cities typed in full or in part, each asked both ways in alternating
order, time inside the Worker:

| | p50 | p95 | p99 | Requests | Records read | Rounds p50 / p95 |
|---|---|---|---|---|---|---|
| Before | 1444 ms | 3016 ms | 3454 ms | 26.1 | 22.9 | 7 / 13 |
| Level 1 | 505 ms | 1177 ms | 1640 ms | 8.6 | 4.3 | 4 / 7 |
| typed in full, level 1 | 480 ms | 1022 ms | 1177 ms | 7.5 | 3.2 | 4 / 6 |
| part-typed, level 1 | 550 ms | 1433 ms | 2123 ms | 9.7 | 5.4 | 5 / 8 |

From outside add about 45 ms. The aim was p50 under 500 ms and p95 under
1.2 s: reached for names typed in full, a little over for part-typed ones.
What is left there: stems that begin too many words to list ("guang",
"shir"), where level 1 cannot tell and reads as before, and the extra lists
level 1 reads (up to eight requests in the same round as the three-letter
list). The next index version (v8) answers both with a column that costs
no bytes; see `2026-12-22-v2-index-v8-plan.md`.

**On the new index (v8, switched on 13:16 UTC).** Its prefix lists say
how each word goes on, so the extra lists are not read. Same test, 198
names: p50 527 ms, p95 1146 ms (typed in full 505 / 1102, part-typed 547 /
1501), 8.2 requests, 4.7 records. So about the same as level 1 on v7, not
better: the time is now two record rounds after the list round, and one
slow read in any of them.

**Where this leaves the aim** (p50 under 500 ms, p95 under 1.2 s, no set
worse): p95 is reached, p50 is at 505 to 527 ms. What would bring p50
under: reading the first seven records at once instead of five and then
two (one round less for about half the queries, two more reads each); it
lost when tried in the exact pass on ordinary queries, so it would need
its own measurement for typeahead only. Not done.

**Several words, the last one being typed** ("helsinki cathedral"): the
candidates come from the Helsinki list, and those with no word that begins
with "cathedral" are no longer read: 31 records to 4, 2.2 s to 0.66 s.
Over 110 multi-word queries from the four sets it made no difference
(p50 632 and 659 ms, p95 2.5 and 2.2 s): their slow ones are typos and
addresses, not this. Words that begin very many others ("bridge") are not
covered: "golden gate bridge" still reads 20 records.

**Level 2 (`completions=2`, not the default).** The lists of those words
are where the candidates come from, instead of the three-letter list. It
finds much more, and for that reason it moves cases in the sets:

| | Level 1 | Level 2 |
|---|---|---|
| 400 ordinary names from the index, part-typed (`benchmarks/typeahead-part-typed-400.json`): the record first / in the top five / anything found | 75 / 102 / 261 | 133 / 190 / 394 |
| Divisions set, rank 1 | 867 | 860 (+2 −9) |
| Places set, rank 1 | 1784 | 1772 (0 −12) |
| Addresses, feature-in-place | unchanged | unchanged |

The cases it moves are typeahead cases whose wanted answer is one of many
that fit: "Woodst" wants "Woodstock cabaret valdemoro" and now gets six
towns called Woodstock first; "Guaya" wants Guayaquil and gets Guayas, its
region, then Guayaquil; "Toro" gets Toros, a quarter in Turkey, before
Toronto (that one is a ranking fault). A gentler ranking of part-typed
division names recovers the divisions set (872) but not the places set
(1767). By the rule (no set may lose) level 2 stays off. It is the better
search box by the 400 names; whether the sets' typeahead cases should be
re-drawn is a decision.

**Short prefixes and frequent names from the lookup object.** Not built.
A table of the best five divisions for every prefix of the 550,000 names
in the name table would be about 60 MB as record numbers (their records
still to be read from R2: saves the list round, about 150 ms) or 3 to 4 GB
with the records in it, which the object has no room for. It would answer
with divisions only, which is what lost cases when the name table was
tried during typeahead. With level 1 at 505 ms it is not needed to reach
the aim.

**The API default.** Stays typeahead on until Brad decides. Bare names of
countries and large cities, first time, inside the Worker:

| | p50 | p95 | Requests | Lists below the place |
|---|---|---|---|---|
| `autocomplete=false` (the page) | 31 ms | 38 ms | 1 | nothing |
| default (typeahead on), now | 480 ms | 1022 ms | 7.5 | streets and businesses of that name |
| default, before today | about 2300 ms | about 3700 ms | 25 | the same |
