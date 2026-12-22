# v2 prototype: a second index version (v8) beside the present one

Date: 2026-12-22. Status: **cost written before building; the build waits for
the Germany rebuild on this machine to finish.** The present index
(`index-v7-2026-12-16.0/`) and its lookup object stay until Brad says
otherwise.

## What changes in v8

1. **Landmarks get their other names.** A place takes the alternate names of
   a building with the same primary name within 150 m, when the place has
   none of its own ("東京タワー" the monument gets "Tokyo Tower" from its
   footprint). Done on the input records, before the index is built.
2. **The typo file says more about each nearby word**: which dictionary block
   holds it and its name signature, 32 bytes a row instead of 20. Rare nearby
   words are then read from the dictionary in the lookup object in one call
   (dozens at once instead of eight reads from R2), and a typo in a name
   followed by a town can be checked against candidates found through the
   other words.

One Worker serves either version: the row width is read from the index's
`meta.json`. Switching is one variable (`INDEX_PREFIX`) and a deploy;
switching back is the same with the old value.

## Cost, before building

| | v7 now | v8 expected |
|---|---|---|
| Index in R2 | 78.0 GB | about 80 GB (typo file 2.99 → 4.78 GB) |
| Lookup object | 552,863 rows, 7.11 GB | about 700,000 rows, 8.9 GB (limit 10 GB per object) |
| Load of the object | | about 700,000 rows written: free inside the 50 million a month included; $0.70 at list price. About 10 minutes |
| Upload to R2 | | about 80 GB, no charge for writes of this count (under 20,000 requests); about an hour |

Under the $5 limit for the load.

**While both versions are kept** the month costs more, and this is over the
$2 a month named for the object, so it is written here plainly:

| Kept side by side | Extra per month | Extra per day |
|---|---|---|
| Second index in R2 (80 GB at $0.015) | $1.20 | $0.04 |
| Second lookup object (8.9 GB at $0.20; the 5 GB included is used by the first) | $1.78 | $0.06 |
| Together | about $3.00 | about $0.10 |

After Brad picks one and the other is removed, the month is back to about
$1.20 for R2 plus $0.42 (v7) or $0.78 (v8) for the object.

## Order of work

1. Join building names to places (one pass over the place records).
2. `proto-build`, `proto-accel`, `proto-pointers`, `proto-names` into
   `index-v8-2026-12-16.0`, with `compute heavy`.
3. All four accuracy sets locally, looked-at and held-out, against v7.
4. Only if no set loses: upload, load a second lookup object (named by the
   new version), switch `INDEX_PREFIX`, check v1 before and after.
5. Switch back, if needed: `INDEX_PREFIX = "index-v7-2026-12-16.0/"` in
   `crates/geocoder-proto-worker/wrangler.toml` and `wrangler deploy`. The v7
   object and files are untouched, so this is immediate.
