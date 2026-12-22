# v2 prototype: shortening the records and house-number rounds (plan)

Date: 2026-12-22. Status: **plan with estimates; nothing built, the index was
not rebuilt.**

## Where the time is

From the per-read logs of the 400-query sample (nothing cached, R2 only):

- Reading records is 47% of query time. A query makes 7.6 record requests on
  average (median 3, 90th percentile 16) in 1.44 rounds, and returns 3.9
  results.
- A records round takes as long as its slowest request. Drawing from the
  measured request times, a round of 1 request takes 191 ms on average, 3
  take 268 ms, 5 take 308 ms, 8 take 346 ms, 12 take 382 ms.
- Rounds have two typical sizes: one request (123 of 576 rounds) and about
  ten (98 rounds), the size of one batch of candidates.
- A quarter of queries (100 of 400; every address query) then read house
  numbers in a further round of 160 ms on average, because the pointer to a
  street's house numbers is inside the street's record.

## Changes, cheapest first

| # | Change | Needs | Estimated saving |
|---|--------|-------|------------------|
| 1 | House-number pointers in a small file of their own, keyed by record number, held by the lookup object. Numbers are then read alongside the records. | A new derived file, written after the build like the other derived files; no change to existing files. Size not yet counted: roughly 100 MB if about 9 million streets have numbers, which is my guess from the size of the numbers file. | About 150 ms on address queries (a quarter of the sample), 5% of all query time |
| 2 | Size the first batch of records so a second round is rarely needed (0.44 extra rounds per query today). | Query code only. | Up to 110 ms per query on average (0.44 rounds of 251 ms), less whatever the larger first round costs (about 30 ms) |
| 3 | Fetch fewer records per round: check city and kind from what the posting already holds before fetching, so mostly the records that will be returned are read (3.9 per query, not 7.6). | Query code; possibly a few more bits per posting, which would mean a rebuild. | A round of 8 to 10 requests becoming 3 to 4 saves about 80 ms per round |
| 4 | Smaller record blocks for the most-read records (large places, divisions), so they stay in the caches longer and cost less to transfer. | Rebuild. | Not estimated; affects repeats more than first-time queries |

Changes 1 to 3 together: about 150 to 250 ms off a first-time query that
takes about 700 ms at the median today, most of it on address queries.

## Order and checks

1. Change 2 first: no data change, measurable in an hour on the same 400
   queries, and results must stay identical on the four accuracy sets.
2. Change 1 next: the builder writes the pointer file from data it already
   has; the query falls back to the pointer in the record when the file or the
   object is missing.
3. Change 3 only if the first two leave records as the largest share, since it
   may need a rebuild of the 30 GB postings file.

Each step is measured the same way as tonight: same 400 queries, nothing
cached, variants in rotated order, in-Worker time, results compared.
