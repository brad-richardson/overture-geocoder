# Taiwan house numbers on existing V2 indexes

January 2, 2027. Follow-up to the [Taipei investigation](2027-01-02-v2-international-quality.md).
The baseline is the reader at 1dd5358. All runs used local files.
The same index served each before and after pair.

## Reader change

- Compare digits on Taiwanese address rows after folding full-width digits
  to ASCII. The query tokenizer already folds them. The comparison walks
  the stored number in place, preserving the source spelling and unit.
- Treat 號 as part of the house number, including when separated by a
  space. Never drop it as a place name or use it as a unit.
- For a submitted house query with a street name in Taiwan, require the
  complete token sequence of a matching street name. A lane off the
  requested road can have the same number as a house on that road.
  The stricter rule can sacrifice house matches on partial or misspelled
  roads. Ordinary street and autocomplete results remain available.

This needs no reindexing. It changes neither the encoded number block
nor reverse geocoding. There is no new storage lookup stage.

## Results

Submit `street number, town, TW` to `/v2/search` with limit ten and no
layer restriction or proximity. Town means the last address level. Score
the first returned feature. A component match requires an address with
the original street, town and house number, including 號 when present.
Distance and exact source ID are separate measurements.

| Sample | Component matches before → after | Within 50 m after | Same ID after | Mean logical reads before → after | p95 reads before → after |
|---|---:|---:|---:|---:|---:|
| December Taipei mixed regional index | 0 → 500 / 500 | 497 | 92 | 17.1 → 20.9 | 27 → 37 |
| Older V10 world index, additional July sample | 15 → 2,500 / 2,500 | 2,428 | 1,109 | 35.1 → 19.9 | 66 → 37 |

These source-derived probes measure retrieval with known component
boundaries. They do not estimate accuracy for arbitrary user text or
hosted latency. Neither index is the new December world candidate.

**Taipei.** Reuse the 251,125 eligible December addresses and 500 cases
from the investigation. Build the split index with unmodified address
data, nearby non-address context from V10 within 0.14° per axis of
(121.565, 25.065) and its world division directory. The slice has no
postcode rows. It contains 2,585 address streets and 294,362 context
records. The original address-only fixture also returned 500 correct
components and 92 exact IDs after the change.

For each of 2,998 distinct street, town and digit combinations that
exist both with and without 號, query both forms with ASCII digits.
All 5,996 returned the requested form first. For controls, switch to
the absent form for 500 marked-only and all 134 bare-only combinations.
Use a space before the added marker. Before the complete-street check,
29 controls found the requested number on a different street, usually
a numbered lane. After it, none returned an address in ten.

**V10.** With DuckDB 2.0.1, take the first 2,500 July 22, 2026 Taiwan
rows ordered by `hash(id), id` after requiring nonblank street, number
and last address level. Exclude `hash(id) % 20000 = 0` to avoid the
original country sample. This covers 1,477 distinct town strings.
Typing ASCII digits or joining the street and number without a space
gave the same component score. Omitting town and country reduced
that score to 2,174 / 2,500 and raised p95 to 60 reads.

The queries omit units. Among 976 targets with no stored unit, 974
returned the exact ID. Among 1,524 targets with a unit, only 135 did.
Of 72 first results farther than 50 m away, 71 had a unit on the target
row. Five results exceeded 1 km. Matching a number cannot resolve every
unit or guarantee the right coordinates.

Across the four frozen address suites, all 1,690 per-case V10 report
rows matched the pre-change replay, including strict and historical
ranks and detailed read counts. Check the next world run's `SAMPLE TW`,
`TW_marker` and `TW_no_marker` groups for current-release coverage.
