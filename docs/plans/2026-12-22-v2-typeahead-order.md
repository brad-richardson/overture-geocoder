# Typeahead: the order of half-typed names, and no more empty answers (2026-12-22)

Prototype only. Two changes to the search, both switchable per request,
and what they do on every set. No default between the present and the
wider typeahead was changed; that decision is open.

## 1. A half-typed word that finds nothing is tried the wider way

"windsor", "machu" and "colos" returned nothing in the present typeahead.
The present way looks only at the most prominent entries of the list for
the first three letters; a word whose completions are all outside that
part finds nothing in the strict pass, and the later passes do not help.

Now, when the strict pass finds nothing and the last word is still being
typed, that pass is run once more the wider way (the lists of the words
that begin with what was typed). The retry has its own small allowance of
record reads (16 blocks) and does not take from the later passes.
Switch: `empty_retry=0` gives the old behaviour.

| Set (present typeahead) | First, before → after | In 5 | Nothing returned |
|---|---|---|---|
| Part-typed places, 400 | 75 → 123 | 102 → 176 | 139 → 7 |
| Fair set 1, 298 | 147 → 150 | 207 → 212 | 13 → 0 |
| Fair set 2, 199 | 84 → 84 | 124 → 125 | 4 → 1 |
| Big names, part typed, 450 | 297 → 299 | 339 → 342 | |

(These rows are the retry alone, before the order change below.) No case
lost in any set. Reads on the part-typed set: p50 10 → 13, p95 51 → 50.
The wider typeahead never needed it and is unchanged by it.

## 2. The order: a well-known place before a small one with a shorter name

"paki" gave Pakil before Pakistan, "turk" Turku before Turkey. The score
gave a division a bonus for its importance (population, country or
region), multiplied by the square of how much of the name was typed. With
four letters of "Pakistan" typed that is a quarter of the bonus, while
"Pakil" keeps almost all of its own.

The bonus is now multiplied by the square root of the typed share instead
(`typing_power=0.5`; `typing_power=2` gives the old order). When the
request carries a place to search near, the old power is kept: there,
what is near should still come before a far country half typed (found by
two cases of the places set, "Baba" near Poznań giving Barbados).

How it was chosen: the first fair set was split in two by a hash of the
case id. Powers 2, 1, 0.5, 0.25 and 0 were tried on one half only, with
the part-typed set and the big-names set. 0.5 was the lowest that lost no
case on any of them; 0.25 lost two, 0 lost thirteen. A second rule
(counting an unfinished word less when the name begins with it) helped
nothing and stays off.

The figure, on what was not tuned on. Old = before both changes; new =
both.

| Set | Variant | First, old → new | In 5 | In 10 |
|---|---|---|---|---|
| Fair set 2 (199: 99 towns, 60 landmarks, 40 airports) | present | 84 → 92 | 124 → 125 | 132 → 133 |
| | wider | 82 → 91 | 119 → 121 | 132 → 132 |
| Fair set 1, the half not tuned on (121) | present | 61 → 66 | 81 → 83 | 82 → 86 |
| | wider | 60 → 64 | 84 → 84 | 89 → 89 |
| Fair set 1, whole (298) | present | 147 → 155 | 207 → 212 | 212 → 219 |
| | wider | 139 → 151 | 214 → 214 | 223 → 223 |

Case by case on the two untouched parts: 9 and 10 first places gained on
set 2 (present, wider), 6 and 5 on the other half, and one lost on each:
"gazi" now gives Gaziantep before Gazipur, and "rio" gives La Rioja before
Rio de Janeiro. Both are a larger or higher-class division overtaking the
one meant, which is the rule working as written.

In set 2 the towns go from 58 to 65 first (present) and 57 to 65 (wider);
landmarks 12 → 13 and 11 → 12; airports stay at 14 of 40.

The second fair set: the largest town of each of the next 100 countries by
population that the first set did not use (GeoNames), 60 landmarks with
55 to 77 Wikipedia language links (Wikidata, at most 12 per class), and
40 airports by passengers a year (Wikidata P3872). Made by
`scripts/proto_make_fair_typeahead_cases_2.py`; nothing was tuned on it.

## 3. Every set, before and after both changes

Local, index v8, case by case against the last run.

| Set | Before | After | Lost | Gained |
|---|---|---|---|---|
| Written addresses, 397 | 368 | 368 | 0 | 0 |
| Missing house number, 100 | 89 | 89 | 0 | 0 |
| Numbered streets, 293 | 292 | 292 | 0 | 0 |
| Addresses, 900 | 883 | 883 | 0 | 0 |
| Feature in place, 1,250 | 1,188 | 1,188 | 0 | 0 |
| Divisions, 900 | 867 | 871 | 0 | 4 |
| Places, 2,000 | 1,787 | 1,787 | 0 | 0 |
| Part-typed places, 400 (present / wider) | 123 / 133 | 125 / 135 | 0 | 2 / 2 |
| Big names, whole (present / wider) | 406 / 408 | 406 / 408 | 0 | 0 |
| Big names, part typed (present / wider) | 299 / 282 | 310 / 300 | 0 | 11 / 18 |

No result in the places set changed rank.

## 4. Present against wider, after the changes

The wider typeahead lost eleven first places to the present one on the
first fair set; with the new order it loses five and gains one. With the
retry the present one no longer returns nothing.

| Set | First, present / wider | In 5 | In 10 |
|---|---|---|---|
| Fair set 1, 298 | 155 / 151 | 212 / 214 | 219 / 223 |
| Fair set 2, 199 | 92 / 91 | 125 / 121 | 133 / 132 |
| Part-typed places, 400 | 125 / 135 | 177 / 190 | |
| Big names, part typed, 450 | 310 / 300 | 342 / 338 | |

The two are now close. Wider is still ahead where an everyday place is
half typed near the user (the 400 set); present is ahead where a big name
is half typed with nothing else to go on.

## 5. Landmarks: what the order cannot do

Landmarks stay weak: 8 and 6 of 80 first in set 1 (present, wider), 13 and
12 of 60 in set 2. The order change does not help them, and no signal now
in the index can:

- a place's prominence is a weight for its category (every monument has
  the same 255, wherever it is and however small), plus a few bits for
  website, phone, brand and number of sources. Nothing says that one
  monument is known the world over and another is a plaque;
- so "eiffel" in the wider typeahead gives Eiffelton, a small town, before
  the tower; and the tower in Paris cannot be told from the places named
  after it by anything stored.

Of the 74 landmarks of set 1 that are not first in the wider typeahead,
55 have a record under the name typed and are ranked low: 18 of them with
three or four letters typed, where hundreds of names begin the same way;
13 are second to fifth; 24 are below fifth or not returned. What is first
in their place is a town or region 34 times of 55 and another place 16
times. With the whole name typed and typeahead off, 33 of the 80 are
first and 60 are in the first ten.

What would help is in the next-index plan: a measure of how well known a
place is, taken from an open source and stored in the byte that now holds
the category weight.

## Not looked into

- "fush" (Fushun) returns the town in the present typeahead and not in
  the first ten of the wider one.
- "turk" under the wider typeahead gave a different order with a
  different `limit`. Not rechecked after the order change.
- "main st stoneh": a half-typed town after a street finds no Main Street
  in Stoneham.
