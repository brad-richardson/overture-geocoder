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

So v8 is loaded as **two objects from the start**:

| Object | Files | v8 size | Room |
|---|---|---|---|
| `<index version>` | dictionary, areas, towns, house-number pointers, name table | about 3.9 GB | 2.5 times |
| `<index version>#typos` | typo file | about 5.0 GB | 2 times |

The Worker sends each read to the object that holds its file; a round that
needs both makes two calls side by side. The typo file is only read after
the exact pass has found nothing, so ordinary queries still make one call.
The same rule splits further if a file ever nears 10 GB on its own: by
row number, `#typos-0`, `#typos-1`, half each. Storage is billed by the
gigabyte whatever the number of objects, so the split costs nothing.

## When the old version can go

Both are kept from the day v8 is switched on. If no set loses and nothing
is reported against it, **v7 (R2 prefix `index-v7-2026-12-16.0/` and its
lookup object) could go from seven days after the switch**; the date is
written here when the switch happens. Removing it is Brad's: this plan
deletes nothing. Until then the two together cost about $3 a month more
(10 cents a day).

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
