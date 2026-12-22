# A fair typeahead set: present against wider (2026-12-22)

For Brad's decision between the present typeahead (`completions=1`, the
default) and the wider one (`completions=2`). Nothing was tuned on this
set and no default was changed.

## The set

`benchmarks/typeahead-fair-cases-v1.json`
(`scripts/proto_make_fair_typeahead_cases.py`, run and scored by
`scripts/proto_run_fair_typeahead.py`): 298 beginnings of names. What is
well known is decided by open measures, not by this geocoder's ranking:

| group | cases | how chosen |
|---|---|---|
| countries | 40 | the 40 with the most people (GeoNames) |
| towns | 178 | GeoNames towns by population: the first 100, then every 11th of the next 880 |
| places | 80 | the landmarks with the most Wikipedia language links (Wikidata), 78 to 193 links each: Eiffel Tower, Lake Baikal, Louvre, Statue of Liberty, Hagia Sophia, Machu Picchu … |

Each name gets one beginning, by a rule picked by a hash of the name, typed
in lower case without accents: **short** (3 letters, 4 for a name of 8 or
more: "ind", "shen"), **half** ("eiffel", "baod"), **nearly whole** (all
but the last two letters, or the first word and two letters of the next:
"germa", "burj kh").

Right means: a country with the code meant; a division with one of the
town's names (GeoNames lists them in many languages) within 50 km; a place
with one of its Wikidata names within 5 km. Counted first, in the first 5,
and in the first 10.

Two limits of the set, so it is read for what it is:

- The Wikidata query was run class by class, and the largest classes
  (mountain, lake, island, tower) timed out, so the places lean to ancient
  sites and buildings. Airports were left out: their link counts are
  swollen by bot-made articles (Dong Hoi Airport had 172).
- A three-letter beginning has many right answers ("kan" is Kano, and also
  Kanpur and Kansas). The set counts only the one it drew, so "short" rows
  understate both settings alike.

## Result

Live (Worker version ced5d87d, v8 index), 298 requests each, no errors;
every rank is the same locally.

| | present | wider |
|---|---|---|
| first | 148 (50%) | 140 (47%) |
| in the first 5 | 209 (70%) | 217 (73%) |
| in the first 10 | 214 (72%) | 226 (76%) |
| nothing returned at all | 13 | 0 |
| reads p50 / p95 | 13 / 35 | 14 / 36 |
| time in the Worker, p50 / p95 | 832 / 1,984 ms | 804 / 1,592 ms |

| group | first, present | wider | in 5, present | wider | in 10, present | wider |
|---|---|---|---|---|---|---|
| countries (40) | 28 | 26 | 40 | 40 | 40 | 40 |
| towns (178) | 112 | 107 | 152 | 153 | 153 | 156 |
| places (80) | 8 | 7 | 17 | 24 | 21 | 30 |

| beginning | first, present | wider | in 5, present | wider |
|---|---|---|---|---|
| short (102) | 47 | 44 | 74 | 72 |
| half (96) | 37 | 32 | 59 | 64 |
| nearly whole (100) | 64 | 64 | 76 | 81 |

Case by case, wider against present: first place gained 3, lost 11; in the
first 5 gained 11, lost 3.

## What the two do differently

**The present one returns nothing for some whole words.** 13 beginnings
give an empty list: "windsor", "machu", "samarka", "banjarmas", "ausch" and
eight more (9 places, 4 towns; all "half" or "nearly whole", none
"short"). Typing "windso" and "windsor" gives nothing, live; "windsor "
with a space after it gives Windsor. The wider one returns Windsor for all
three. This is the plainest difference, and the one a person would notice.

**The wider one puts small places with short names first.** Its 11 lost
first places are all of one kind: "paki" gives Pakil (a town in the
Philippines) before Pakistan, "bata" gives Bata before Batam, "calo" a
neighbourhood called Calo before Caloocan, "louis" Louisiana before
Louisville, "eiffel" a locality called Eiffelton before the Eiffel Tower.
In 10 of the 11 the right answer is second.

**Places are weak in both.** 8 or 7 of 80 first, 17 or 24 in the first
five. For "stat", "colo", "louv" both settings list towns and regions; a
landmark comes up only once most of its name is typed.

## What I would do

Take the wider one. For a list that is read while typing, being in the
list is what counts, and it is in the first five 8 more times, in the
first ten 12 more times, never returns an empty list on this set, and
costs one read more at the median with no more time. Its loss, three
points of first place, is one ordering fault (a small place whose whole
name is what was typed so far comes before a far more important one whose
name goes on), which can be worked on afterwards with this set and the
four older ones as the check.

Against: the 400-case typeahead set drawn from our own data is where the
wider one was measured before; that result stands as it was reported and
is not repeated here. The decision is Brad's; the default is unchanged.

## Not looked into

- "turk" with `limit=10` puts Turku before Türkiye under the wider
  setting; with `limit=4` Türkiye is first. The order depends on how many
  results are asked for, which it should not.
- "hagia" lists a Hagia Sophia in Turkey first that is not within 5 km of
  the one in Istanbul; the Istanbul one is third under the wider setting
  and absent under the present one.
