# Natural features from the base theme — plan and trial, 2026-12-23

PROTOTYPE, not built for the world. The index reads places, streets, named
buildings, addresses and divisions. Lakes, seas, capes, peaks and islands
as such are in Overture's base theme, which it does not read: "Lake Baikal"
answers a restaurant named after it.

## How much is missing

207 well-known lakes, seas, capes, mountains and islands (Wikidata, most
language editions per class; `benchmarks/natural-feature-names-v2.json`),
asked by English name. An answer counts when it lies near the feature,
whatever it is, which flatters the index.

| | n | first, whole name | first five | first, typed 60% | named in base |
|---|---|---|---|---|---|
| lakes | 33 | 21 | 29 | 5 | 29 of 32 |
| seas | 44 | 14 | 26 | 13 | 39 |
| capes | 44 | 24 | 28 | 4 | 33 |
| mountains | 43 | 17 | 24 | 2 | 32 |
| islands | 43 | 22 | 30 | 15 | 38 |
| all | 207 | 98 | 137 | 39 | 171 of 206 |

World v9 and planet v8 give the same row. Of the 98 found first, 69 are a
business, street or building named after the feature and standing near it.
Of the 108 not found first, 91 are named in base.

## Trial

Trial area of v9 (Netherlands and North Rhine-Westphalia, New York).
Admitted: water `lake reservoir bay cape strait sea ocean lagoon`; land
`peak volcano island islet peninsula archipelago mountain_range glacier
cave_entrance`; land use `national_park park nature_reserve`. Never
transit, and not `downhill`, `residential` or other land use: 18 ski runs
are named Mont Blanc. One row per name and class per 0.2 degree cell, the
largest; every common name as an alternate; shown as a place with its class;
prominence 120, up to +70 by size, +20 with a Wikidata id.

| | before | after |
|---|---|---|
| records | 9,888,991 | 9,950,973 (+61,982, +0.63%) |
| index | 5,394 MB | 5,416 MB (+0.41%) |
| 166 well-known features in the area, first by whole name | 114 | 136 (102 the feature itself) |
| the same, typed 60% | 84 | 90 |
| 520 in-area cases of the seven sets, first, whole | 466 | 465 |
| the same, typed 60% | 301 | 300 |

False matches among the 520: one whole ("Lonesome Bay": the bay before the
place of that name) and one typed ("Fordon Avenue P" took "Gordon Avenue
Park" as a typo). A base feature was among the first five in 5 and 6 cases.
Two of the 166 moved to another lake or peak of the same name. Still
wrong after: mostly a street named after a lake before the lake
("Drontermeer"), which the prominence rule above is too weak for.

## Plan

1. Fetch the admitted classes for the world (names only; the trial area
   took minutes) and count rows before anything else: the world size is an
   estimate until then, about half a percent of the index.
2. Project, stamp and join as in the trial; tune prominence on the 207 and
   the 166 so a feature outranks things named after it, with the seven sets
   as the guard.
3. Second mechanism, for features classed oddly in base: where a base or
   building row has the same primary name as a place within a short
   distance, give the place its other names. Measure wrong joins first.
4. Goes into v10 with the other index-side notes ("Sta" for "Santa").
