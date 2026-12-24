# v2 prototype: lookup files in a Durable Object

Date: 2026-12-22. Prototype only (`geocoder-v2-proto` and the new
`geocoder-v2-lookup`). v1, its bucket, `geocoder.bradr.dev` and `main` are not
touched.

## What moves

| File | Bytes | Rows of 12,288 bytes |
|------|-------|----------------------|
| `terms-inline.dict` (word dictionary) | 3,075,172,071 | 250,258 |
| `fuzzy.bin` (typo directory) | 2,987,272,480 | 243,105 |
| `areas.bin` (area directory) | 378,645,168 | 30,815 |
| `locality.bin` | 21,707,460 | 1,767 |
| **Total** | **6,462,797,179** | **525,945** |

One row is one 12 KB piece of a file, keyed by file and piece number. Never one
row per word. Postings, records and house numbers stay in R2.

## Expected cost, written before loading

Prices from Cloudflare's Durable Objects pricing page, read 2026-12-22.

**The load itself (once per index):**

| Item | Amount | Cost |
|------|--------|------|
| Rows written | 525,945 (hard cap in the loader: 552,242, which is 5% over) | $0 inside the 50 million included; $0.53 at list price |
| Requests to the object | about 1,400 | $0 (1 million included) |
| R2 reads by the loader | about 1,400 | under $0.01 |
| Duration | about 15 minutes at 128 MB, 115 GB-s | under $0.01 |
| **Total** | | **under $1 even with no allowance left** |

**Per month at today's traffic (160,710 requests in 30 days):**

| Item | Amount | Cost |
|------|--------|------|
| Stored data | about 6.7 GB | $0.34 after the 5 GB included; $1.34 with no allowance |
| Requests | 2 per search, 0.32 million | $0 (1 million included) |
| Rows read | about 30 per search, 5 million | $0 (25,000 million included) |
| Duration | at most one object in memory all month, 337,000 GB-s | $0 inside the 400,000 GB-s included |
| **Total** | | **$0.34 (at most $1.34)** |

Both are under the limits set for going ahead (load under $5, month under $2).
The account has no other Durable Objects, so the included allowances apply;
without them duration could add up to $4.21 a month.

## What was loaded

| | Expected | Actual |
|--|----------|--------|
| Rows written | 525,946 | 525,946 (the object's own counter; cap 552,243) |
| Calls to the loader | about 1,400 | 1,317 |
| Time | about 15 minutes | 7 minutes 47 seconds |
| Stored | about 6.7 GB | 6.76 GB |

The loader was also tried against its guards before the full load: loading a
piece twice writes nothing the second time, a file outside the list is
refused, and "complete" is refused until every row is present.

## How it is wired

- Worker `geocoder-v2-lookup` (`crates/geocoder-proto-lookup`) owns the
  object. `geocoder-v2-proto` reaches it through a binding; the loader and
  test doors need a secret token.
- All reads of the four files asked for in one step go to the object in one
  call. Postings, records and house numbers go to R2 as before.
- Order for every read: memory, the data centre's cache, the object, R2.

## R2 stays the fallback (tested by making the object fail)

| Test | What happened |
|------|---------------|
| Object not yet loaded (during the load) | It answers "not loaded"; all its reads came from R2; same results |
| Object returns errors | Reads came from R2; same results; query took 736 ms against 682 ms with the object |
| Object takes 3 s to answer | The Worker waits 400 ms once, reads R2, and that isolate then leaves the object alone for 30 s. First query 1256 ms, later ones 792 ms; same results |
| Switch back to normal | The object is used again |

## Tied to the index version

The object is found by the index version's name (`index-v7-2026-12-16.0/`),
it records the version it was loaded from, and it answers only when the
request names that version and the load was checked complete. A Worker
pointed at a new index asks a different, empty object, which answers "not
loaded", so every read goes to R2. An old dictionary cannot be mixed with a
new index.

Monthly release, in order:

1. Build the index and upload it to R2 under its new prefix (as today).
2. Load a new object for the new prefix (8 minutes), then "complete".
3. Point the Worker at the new prefix (`INDEX_PREFIX`, one deploy). Queries
   use the new object at once; had step 2 been skipped they would still
   answer, from R2.
4. After the usual waiting period, wipe the old object (one call).

Cost per release: 525,946 rows written plus the old rows deleted, about 1.05
million rows against 50 million included ($1.05 at list price), about 1,400
requests, and 6.8 GB of extra storage for the days both exist (about $0.05 a
day at $0.20 per GB-month).

## Measured: same 400 queries, nothing cached, order rotated

In-Worker ms; "today" is the same Worker with `lookup=0`. Results were
identical for every query. Machine load 23 to 27; client overhead 35 ms.

| Queries | Variant | p50 | p90 | p95 | p99 | Mean | R2 requests per query |
|---------|---------|-----|-----|-----|-----|------|------------------------|
| All 400 | today | 661 | 1540 | 2076 | 2925 | 827 | 17.6 |
| All 400 | object | 593 | 1371 | 1834 | 2795 | 729 | 10.7 |
| 100 typo-style cases (separate run) | today | 1366 | 2163 | 2572 | 3569 | 1415 | 32.2 |
| 100 typo-style cases | object | 1280 | 2253 | 2418 | 3319 | 1377 | 23.8 |
| The 9 of 400 that read the typo directory | today | 2027 | n/a | n/a | n/a | 2719 | 73.1 |
| The 9 of 400 that read the typo directory | object | 2284 | n/a | n/a | n/a | 2018 | 44.0 |

- The object makes a query about 10% faster at the median (68 ms) and 12% on
  average, and takes 39% of the R2 requests away. It was faster in 65% of
  paired queries. A query makes 1.5 calls to it, 40 ms each.
- For typos the gain is smaller than the probe suggested (6% at the median).
  Most typo-style queries never reach the typo directory, and those that do
  spend most of their time on postings and records afterwards, which are
  still in R2.
- The largest share of time is still the records round; see
  `2026-12-22-v2-records-round-plan.md`.

## A user far from the object

The object lives where it was first used (eastern North America, like the R2
bucket). Measured from the Boston data centre to small test objects placed
elsewhere, which is the same distance a far user's Worker would cover:

| Object placed in | One block | 12 blocks in one call |
|------------------|-----------|-----------------------|
| Same region | 24 ms | 39 ms |
| Western Europe | 86 ms | 130 ms |
| Asia-Pacific | 210 ms | 279 ms |

So a search from Europe pays about 60 to 90 ms more per call to the object
and one from Asia about 190 to 240 ms, 1.5 calls per query. R2 has the same
problem (one bucket, same region) for its 10 requests in two or three rounds,
which was not measurable from here; it should cost at least as much per
round.

Copies per region are not needed yet. The cheaper fix is to let Cloudflare
run the Worker near its data ("Smart Placement"), so a far user pays the
distance once per query, not once per round. That is untested. Copies (one
object per region, 6.8 GB and one load each) only make sense if most traffic
comes from one far region.

## Removing it, and what is paid if it is forgotten

1. Take the `LOOKUP` binding out of
   `crates/geocoder-proto-worker/wrangler.toml` and run `wrangler deploy`
   there. (Or leave it: with `lookup=0`, or with the object gone, queries
   read R2.)
2. `wrangler delete --name geocoder-v2-lookup` deletes the Worker, the object
   and all its data.

If it is forgotten and unused: stored data only, 6.76 GB at $0.20 per
GB-month after the 5 GB included, about $0.35 a month. No requests, rows or
duration are charged for an object nobody calls. The two far test objects
were wiped after measuring.


## Addition: house-number pointers (written before loading them)

`pointers.bin` says, for each of the 17,424,514 address streets, where its
house numbers are in `numbers.bin`, so they can be read alongside the
street's record and not in a round of their own. It is written after the
build from `records.bin` (19 seconds) and is 278,792,224 bytes.

| | Pointers alone | Everything in the object together |
|--|----------------|-----------------------------------|
| Rows of 12 KB | 22,689 | 548,635 |
| Rows written by the load | 22,689 (cap for the object rises to 576,066) | |
| Load cost | $0 inside the allowance; $0.02 at list price; about 60 calls | under $1 |
| Stored | 0.29 GB | about 7.05 GB |
| Per month at today's traffic | $0.06 | $0.41 after the 5 GB included |

Under the limits (load under $5, month under $2), so it goes ahead. The file
is also in R2 under the index prefix, which is the fallback, and an index
without it (no `pointer_rows` in `meta.json`) finds house numbers through
each street's record as before.

## Addition: exact names of countries, regions and large towns (2026-12-22)

Written before loading.

A query that is just the name of a country, a region or a large town
("chicago", "germany") cost a first-time p50 of 579 ms and p95 of 1083 ms
(418 names measured: all 218 country names p50 606 / p95 1165, the 200 most
prominent cities p50 538 / p95 932; 6.7 R2 requests each). One word with a
long list is read, then five record blocks.

`names.bin` holds, for every name of every country, dependency and region and
of every town or county of prominence 220 or more (17,861 divisions, 302,961
names), the record it names. The query's first call to the object asks for the
page of its own text as well; if the best record there scores 1.05 or more it
is the answer and nothing is read from R2.

| | Expected |
|---|---|
| File | 51,949,568 bytes, built in 43 s from `records.bin` |
| Rows in the object | 4,228 (12 KB each) |
| Load | 11 calls, free inside the allowance; $0.004 at list price |
| Storage | +0.05 GB, +$0.01 a month |
| Requests | none added: the page rides in the call the query already makes |
| Everything in the object together | 552,863 rows, 7.11 GB, about $0.42 a month |

Under the limits given ($5 load, $2 a month). The version tie and the R2
fallback are unchanged: the file is also in R2 under the same index version.

What changes for the person searching: for such a name only divisions are
listed. Businesses and streets that share the name ("Germany", a shop in
Amsterdam) no longer follow below; they are found by adding a town.

### Result

Loaded: 4,228 rows in 11 calls, a few seconds. The object is complete with
552,863 rows and 7,109,787,648 bytes.

Same 419 names, first time, nothing cached, in-Worker ms:

| | p50 | p95 | p99 | R2 requests | Rank-1 |
|---|---|---|---|---|---|
| Before | 579 | 1083 | 1777 | 6.7 | 414 of 418 |
| With the name table | 29 | 36 | 58 | 0 (one call to the object) | 414 of 419 |

The top answer is the same for every name. Eight country names with several
words also make a second call (25 to 122 ms). With the object switched off
(`lookup=0`) the same page is read from R2 and the answer is the same
("chicago" 94 ms, "germany" 115 ms). All four accuracy sets: no case lost,
one division case gained; top-10 unchanged.
