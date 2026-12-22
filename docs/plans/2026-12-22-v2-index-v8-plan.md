# v2 prototype: a second index version (v8) beside the present one

Date: 2026-12-22. Status: **built, loaded and switched on at 13:16 UTC on
2026-12-22.** The prototype (`geocoder-v2.bradr.dev`) serves
`index-v8-2026-12-16.0/`. The earlier index (`index-v7-2026-12-16.0/`) and
its lookup object are untouched and stay until Brad says otherwise.

## Result

| | v7 | v8 |
|---|---|---|
| Addresses, rank 1 | 879 of 900 | 879 |
| Feature in place | 1188 of 1250 | 1188 |
| Divisions | 867 of 900 | 867 |
| Places | 1784 of 2000 | 1787 (+3, none lost) |
| Held-out part of all four | 1405 of 1510 | 1405 |
| "tokyo tower" | other places called Tokyo Tower; the monument not listed | the monument first |
| "Hytco Moss Point", "Delent Saint-Estève" (typo before a town) | nothing | found |
| "Kani Traders Bengaluru", "Kuka Denpasar" | nothing / another place | unchanged: not fixed |
| Typeahead, big names, first time, inside the Worker | p50 505 ms, p95 1177 ms | p50 527 ms, p95 1146 ms |

The local run; the live run against the switched Worker is noted at the
end of this file when it finishes. 52,231 places took another name from
their building.

**One fault found by the live run, fixed at 14:51 UTC.** The first live
run of the places set gave 1777, ten below the local 1787 and seven below
v7. Cause: the typo file is now 4.78 GB, and one page offset was computed
in the Worker's 32-bit integers, so typo rows past 4 GiB were not found
there (the local builds are 64-bit and could not show it). 11 typo cases.
From 13:16 to 14:51 the prototype served v8 with this fault. Fixed by
computing the offset in 64 bits; the live sets were run again afterwards
(end of this file).

**To switch back:** in `crates/geocoder-proto-worker/wrangler.toml` set
`INDEX_PREFIX = "index-v7-2026-12-16.0/"` and `LOOKUP_TYPOS_OBJECT = "0"`,
then `wrangler deploy`. Immediate; nothing of v7 was changed.

**What it cost.** Upload: 79.83 GB in 23 objects, about eight minutes, no
charge. Load: 698,760 rows written into two objects (3.99 GB and 5.01 GB)
in about six minutes; inside the monthly allowance, $0.70 at list price.
Three builds of 35 to 45 minutes on this machine (the first two each
showed one thing still missing for "tokyo tower").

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

3. **Typeahead: prefix lists say how each word goes on** (decided before
   the build, so the long build runs once). A word being typed is looked up
   by its first three letters; "moz" lists Mozart beside Mozambique, and
   their records were read only to be turned down. In v8 each entry of a
   three-letter list carries one bit each for its word's first four, five
   and six letters and one for the whole word, in the 32 bits that held a
   value such entries never used. **No size change.** Measured on the
   Massachusetts test index (328 part-typed names): records read per query
   27.6 → 9.2 on average.

   On v7 the same saving is had another way (level 1: the lists of the
   words that begin with what was typed are read too, up to eight more
   requests in the same round). v8 needs none of those.

   Not put in: longer prefix lists (four and five letters). They would add
   about 60% to the postings (30 → 48 GB) for what the bits give for
   nothing.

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

## The lookup object's 10 GB limit

v7 holds 6.80 GB of files in 7.11 GB of database. v8 adds 1.79 GB (the
wider typo file), about 8.9 GB: under the limit, with about 10% to spare.
Overture grows a few percent a release, so **one object would be full
within about three releases**. A full object refuses writes: the load of
that release would stop part-way, the Worker would find the new object
incomplete and read those files from R2 (slower, never wrong), and the old
version would go on serving until the switch. Nothing breaks, but the
release would not go out.

So v8 was loaded as **two objects from the start**:

| Object | Files | v8 size | Room |
|---|---|---|---|
| `<index version>` | dictionary, areas, towns, house-number pointers, name table | 3.99 GB | 2.5 times |
| `<index version>#typos` | typo file | 5.01 GB | 2 times |

The Worker sends each read to the object that holds its file; a round that
needs both makes two calls side by side. The typo file is only read after
the exact pass has found nothing, so ordinary queries still make one call.
The same rule splits further if a file ever nears 10 GB on its own: by
row number, `#typos-0`, `#typos-1`, half each. Storage is billed by the
gigabyte whatever the number of objects, so the split costs nothing.

## When the old version can go

Both are kept since the switch on 2026-12-22. If nothing is reported
against v8, **v7 could go from 2026-12-29**: the R2 prefix
`index-v7-2026-12-16.0/` (78 GB) and the lookup object named
`index-v7-2026-12-16.0/` (7.11 GB). Removing them is Brad's; nothing here
deletes anything. Until then the two together cost about $3 a month more
(10 cents a day): $1.20 for the second index in R2 and $1.80 for the
second set of lookup objects.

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

## The live run after the switch (2026-12-22, after the fix at 14:51 UTC)

All four sets against `geocoder-v2-proto` on v8, after the 32-bit fix, at
the rate limit's pace: 879 / 1188 / 867 / 1787, the same as the local run
case for case, no request failed. Against v7's live run (879 / 1188 / 867 /
1784): three places cases gained, none lost in any set.
