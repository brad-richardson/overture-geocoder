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

## Trial of the open points (same day, later)

Pass marks, written before each run: no set lower than v9 (520 in-area
cases: 466 first whole, 301 typed, 483 and 361 in five), the 166 features
first by whole name at least 136, index at most 2% larger than 5,394 MB.

**Other names onto a place** (`scripts/proto_join_base_names.py`). A place
or named building takes the other names of a base row with the same primary
name at the same spot. First rule (any base row, box widened by 300 m):
1,301 places took names, and the list showed the wrong kind at once: every
business called "Long Island" or "Lake Ontario" lies inside that feature's
box. Two limits removed them: the base row is no wider than about 1 km (a
lake or an island gets a record of its own instead), and a transit row
names only a place that is transport itself ("Grand Central" the bank).
After: 534 places took names. The 27 business-like joins left, read one by
one, are a business that carries the landmark's name at the landmark
(a restaurant "Jean de Nivelles" at the statue, a hotel "Amerikaans
College" in the college): the name taken is a translation of the name the
business already has. Searches by the other name now find the thing:
"Zeeland Bridge", "Tour CN", "Zollverein Coal Mine Industrial Complex",
"Red Cliff", "American College" (none found by v9).

**Prominence**, four runs, all with the name join:

| run | base rows | index | 520 whole / typed | 166 features whole / typed | the feature itself first |
|---|---|---|---|---|---|
| v9 | 0 | 5,394 MB | 466 / 301 | 114 / 84 | |
| A: floor 120 + size + Wikidata (the first trial) | 61,982 | +0.42% | 465 / 300 | 136 / 90 | 102 |
| B: 20 + size + Wikidata + 15 per other name | 61,982 | +0.42% | 465 / 300 | 134 / 101 | 102 |
| C: no floor; parks, reserves and reservoirs only with a Wikidata id or another name | 30,356 | +0.20% | 466 / 301 | 128 / 88 | 43 |
| **D: C, plus 130 for a Wikidata row at least 2 km across** | 30,356 | +0.20% | **466 / 301** | **137 / 94** | 81 |

A and B fail the first mark (one case each way: "Lonesome Bay" the bay
before the place; "Fordon Avenue P" taken by "Gordon Avenue Park"). C
passes the sets and fails the features. D passes all three and is the rule
in `scripts/proto_project_base.py`.

False matches of D, one by one. Among the 520 cases: none. Among the 166
features, two moved off the right answer: "Rice Lake" (another Rice Lake,
in the Adirondacks, before the one in Ontario) and "New York Bay" (a bay
of that name in the St Lawrence; v9 was right only by a business in
Manhattan). Still wrong, 29 of 166: a street, a neighbourhood or a
business of the same name before a feature that has no Wikidata id or is
under 2 km (Drontermeer, Zuidlaardermeer, Drachenfels, Kahler Asten,
Griend, Pampus ...), and names base does not carry (New York Harbor, Upper
New York Bay). D moves the known features over the streets; it does not
solve the street named after a small lake, and no rule tried here does
that without losing a case in the sets.

**"santa cr"** needed no index change: a record matched only in its one
form now gives way twice as far when its whole name is that one word
("STA" the company is not "Santa"). World v9, all sets with and without:
nothing moved except fair typeahead v2, 91 to 92.

Not measured in the trial area: the Mausoleum at Halicarnassus itself
(outside it), the world row count, and memory.

## Rule D on cases it had not seen

D passed the marks above by one feature, as the fourth rule tried on the
same 166 and 520. So it was frozen and run once on a new draw. Seed, rule
and marks were written before drawing (seed `v10-holdout-2026-12-23`, order
by sha256 of seed and row id):

- 209 features from every named base row in the trial area, before D's
  admission, in the mix of kinds of the 166 (60 islands, 59 lakes, 58 peaks,
  17 reservoirs, 14 bays, 1 national park), no name of the 166, no name
  twice. Same judging as the 166.
- 200 ordinary cases: 70 places, 65 streets, 65 house-number addresses with
  their locality, none named like an expected answer of the 520.
- Marks: features first by whole name at least 12 points above v9;
  ordinary cases not lower than v9 by more than one, whole and typed.

| | v9 | D |
|---|---|---|
| 209 features, whole name, first | 75 (35.9%) | 146 (69.9%) |
| the same, typed 60% | 44 | 59 |
| 200 ordinary cases, whole, first | 192 | 192 |
| the same, typed 60% | 113 | 113 |

Both marks met; no ordinary case changed its answer's standing either way.
Two features moved off the right answer, both to a same-named feature
elsewhere ("Fox Island", "Mud Lake"). By kind, whole: islands 16 to 47,
peaks 15 to 37, lakes 35 to 45, bays 2 to 10, reservoirs 6 to 6 (an
unnamed-in-Wikidata reservoir is not admitted).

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
