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
