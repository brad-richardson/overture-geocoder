# Japan and Taiwan address quality on the December v2 index

January 2, 2027. These checks explain two outliers in the
[integrated search results](2026-12-31-v2-integrated-forward.md).
They use Overture `2026-12-16.0` and the experimental reader at
`1dd5358`. All number transformations below were local experiments.

## Japan lost a number component in the frozen sample

The [40 Japanese written queries](../../benchmarks/written-address-cases-v1.json)
went from 36 first hits on the older v10 index to two on the December
build. The build's source check found **none of the 40 original IDs**
among eligible December rows. On a [separate sample from December
itself](../../benchmarks/2026-12-31-integrated-sample.csv), 46 of 50
Japanese queries returned the original ID first.

To distinguish an ID change from a change in content, take the union of
boxes extending 0.001° each way from the 40 expected points. Filter the
December address Parquet files on `country = 'JP'`, `bbox.xmin` and
`bbox.ymin`, then measure distance using the actual point geometry.
Of 1,087 rows, all have a street and number, none has a hyphen in
`number`, and all have a null `unit`.

For **all 40** targets, a row within 0.5 m has the expected street,
last address level and just the component **before** the hyphen.
For example, a frozen `6-5` has a nearby `6`. No target has its full
number on the expected street in the expected town within 50 m.
This establishes a change in the available fields at these points.
Several addresses can share a point, so proximity alone cannot
establish that a particular row replaced an old ID.

I replayed the original text against the v2 preview using `/v2/search`,
`limit=10` and autocomplete off. Each response reported
`candidates/2026-12-16.0.53124746993.1`. All 40 first results matched
the expected street and town.

| First result | Cases | Why the strict score rejected it |
|---|---:|---|
| Street | 30 | Requested an address |
| House farther than 50 m | 8 | Outside the location tolerance |
| House within 50 m | 2 | Different structured house number |

All ten houses had the two components joined together, as in `65`
for `6-5`. The historical scorer drops punctuation, which explains
both apparent successes. The strict score found zero matches in the
first ten. A separate `/v2/reverse` check at the expected points with
`layer=address`, `radius=0.05` and `limit=5` found the first component
on the same street in the same town 27 times first and 30 times in five.

Keep this frozen set for detecting false matches. Add a separate current
release sample to track usable coverage. For Japanese multipart numbers,
test requiring the component boundaries to match before returning a
house. A street fallback is more defensible than claiming a precise
match to a different number.

## Taiwan needs both digit folding and a distinct 號 marker

The December country sample returned one nearby address and zero exact
IDs in 50 queries. The [source coverage figures](../../benchmarks/2026-12-31-address-coverage.csv)
show 10,176,720 Taiwanese rows with both a street and a number out of
10,196,806. The reader's query tokenizer folds full-width digits into
ASCII. The stored number comparison key preserves full-width digits,
and the final 號 can become a separate token after the number.

I tested this on a bounded Taipei slice with `country = 'TW'`,
`bbox.xmin` between 121.54 and 121.59 and `bbox.ymin` between 25.04
and 25.09. Of 251,454 rows, 251,125 had nonblank street and number.
Among those, 251,124 had full-width digits and 234,710 ended in 號.
Every one of the 16,415 remaining rows had a unit containing 號.

For each variant, build an address-only index of **all 251,125** eligible
rows with `proto-numbers --block-extents` and `proto-build`. Use the
last address level as town, a blank region and the source postcode,
unit, point and ID. Sort by town, street, original number, unit and ID.
Select 500 targets from the eligible rows by `ORDER BY hash(id), id LIMIT 500`
in DuckDB 2.0.1. Submit `street number, town, TW` to the local
`/v2/search` with `layer=address` and `limit=10`. Apply each edit to
the number in the index input and the query. Compare the returned ID's
**original** street, town and number to the target. Count each column
independently at rank one.

| Number treatment | House | Same street, town and number | Within 50 m | Same ID |
|---|---:|---:|---:|---:|
| Original | 0 | 0 | 0 | 0 |
| Fold digits with NFKC | 33 | 33 | 30 | 4 |
| Fold digits and remove 號 | 500 | 472 | 496 | 88 |
| Fold digits and keep 號 attached using an ASCII placeholder | 500 | 500 | 497 | 92 |

The last row substitutes `h` for 號 so the unchanged parser treats the
marker as part of the number. This measures the value of keeping the
distinction. A real fix should preserve the original display value.
Of 500 queries, 415 omit a unit present in the source and 475 match
multiple rows by street, town and base digits. The gap between getting
the number right and getting the exact ID is substantial. The slice
excludes competing results elsewhere and other layers, so these figures
cannot predict global accuracy.

Removing the marker conflates 2,998 street, town and base-number groups
covering 47,340 rows. It returned the wrong original number for 28 of
the 33 marker-free targets even though the overall nearby count changed
by just one. Test both forms, including a street with both at once.
Prefer a query interpretation that keeps the marker attached and folds
digit width during comparison, while retaining source spelling and unit.
Evaluate that change against the complete index before enabling it.
