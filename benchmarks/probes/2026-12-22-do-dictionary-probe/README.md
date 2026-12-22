# Probe: dictionary blocks in a SQLite-backed Durable Object vs R2

Date: 2026-12-22. Throwaway Worker `geocoder-v2-do-probe` with one object,
holding 16,667 rows of 12,288 bytes (213.6 MB): slices of `terms-inline.dict`
at the size of an average dictionary block. The Worker timed the same slices
from the object (by key) and from R2 (by range), from the BOS data centre.
D1 was dropped from the probe (too expensive in an earlier prototype).

Loading the 200 MB took 18 s (42 calls of 400 rows).

## Lookup time seen by the Worker (ms)

"Not read before" = keys never asked for; for R2 a part of the file that had
not been read that day, for the object the first minutes after a restart and
four idle minutes. "Again" = the same keys straight afterwards.

| Lookup | Store | Not read before p50 / p90 / p99 | Again p50 / p90 / p99 |
|--------|-------|--------------------------------|------------------------|
| 1 block | Durable Object | 24 / 26 / 49 | 24 / 25 / 70 |
| 1 block | R2 | 60 / 96 / 462 | 56 / 68 / 86 |
| 6 blocks, one call | Durable Object | 38 / 41 / 54 | 37 / 38 / 49 |
| 6 blocks, 6 reads at once | R2 | 73 / 153 / 267 | 69 / 103 / 113 |
| 12 blocks, one call | Durable Object | 39 / 46 / 56 | 40 / 42 / 67 |
| 12 blocks, 12 reads at once | R2 | 156 / 208 / 364 | 154 / 180 / 222 |
| 48 blocks, one call (n = 15) | Durable Object | 26 (max 73) | |
| 48 blocks, 48 reads at once (n = 15) | R2 | 452 (max 575) | |

n = 100 single lookups and 50 batches per cell. R2 was faster here than inside
real queries (median 163 to 193 ms per read there), because these reads come
back to back on one busy connection; the object's times do not depend on that.

What it shows:

- A call to the object costs about 25 ms, nearly all of it the hop; 12 blocks
  cost little more than one. Its slowest case stays under 70 ms.
- R2 costs more per read, grows with the number of reads asked for at once,
  and has a long tail.
- The object did not slow down after sitting idle or restarting.

## What it would save in the search

The first round of a query (word dictionary and area lookups, 9 reads on
average) took 125 ms on average in the 400-query sample, and rounds with typo
lookups (73 reads on average) took 1.05 s. Both would become one call of about
40 ms if dictionary, typo and area files (6.5 GB) lived in one object.

Running the whole search inside the object would save nothing more for
postings and records, which stay in R2 (55 GB is over the 10 GB limit per
object): those two rounds cost the same from the object as from the Worker.
It would add a single point that all queries pass through (one thread, one
region). So: use the object as a lookup service for round one, not as the
place the search runs.

## Monthly cost of one 6.5 GB lookup object

Prices from Cloudflare's Durable Objects pricing page (2026-12-22). Traffic
today is 160,710 requests in 30 days on v1; the estimate assumes every one
becomes a v2 search making two calls to the object and reading 15 rows.

| Item | Price | Today (0.16 M searches) | 100 times (16 M searches) |
|------|-------|-------------------------|---------------------------|
| Stored data, 6.5 GB | 5 GB included, then $0.20 per GB-month | $0.30 | $0.30 |
| Rows written per release: 540,000 new + 540,000 deleted | 50 M included, then $1 per million | $0 | $0 |
| Rows read: 15 per search | 25,000 M included | $0 (2.4 M) | $0 (240 M) |
| Requests: 2 per search | 1 M included, then $0.15 per million | $0 (0.32 M) | $4.65 (32 M) |
| Duration: at most one object in memory all month, 337,000 GB-s | 400,000 GB-s included, then $12.50 per million | $0 | $0 (at most $4.21 if the allowance is used elsewhere) |
| **Total** | | **about $0.30** | **about $5 to $9** |

Two conditions behind those numbers:

- Rows must be blocks of about 12 KB, as in the probe. One row per word would
  be over 100 million rows written per release, about $50 to $100 each time.
- During a release the new copy is written before the old one is deleted, so
  storage is briefly double (13 GB, two objects).

For comparison, the R2 reads the object replaces (about 9 per search) cost
$0.36 per million: nothing today, about $50 a month at 100 times the traffic.
So the object is cheaper than R2 for these lookups at any traffic.

## Removal

`wrangler delete --name geocoder-v2-do-probe` removes the Worker and the
object's data. Nothing else was created for the probe.
