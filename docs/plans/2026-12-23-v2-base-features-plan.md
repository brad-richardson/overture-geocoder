# Natural features from the base theme — plan and trial, 2026-12-23

## The decision on one page (2026-12-23)

Candidate: **world v10 with both query-time settings** (on disk only, not
uploaded). v11 was not built: both ways of changing the first other name
lost typed local names in the trial area.

| first place | world v9 (serving) | world v10 + both settings |
|---|---|---|
| 207 well-known natural features, whole name | 98 | **167** |
| the same, in the first five | 137 | 191 |
| the same, typed 60% | 39 | 48 |
| written addresses (397) | 376 | 376 |
| missing house number (100) | 94 | 94 |
| numbered streets, by address (293) | 290 | 290 |
| addresses (900) | 871 | 871 |
| feature in place (1,250) | 1,188 | 1,188 |
| divisions (900) | 871 | **870** |
| places (2,000) | 1,788 | 1,788 |
| fair typeahead v1 (298), first / in five | 155 / 212 | **154** / 212 |
| fair typeahead v2 (199), first / in five | 91 / 125 | 92 / 125 |
| Romance street types, saint towns | | every row equal |
| index size | 82.97 GB | 83.62 GB (+0.79%) |
| storage reads per query (600 queries) | 44.1 | 44.0 |
| build, index stage | 2,459 s, 39.6 GiB | 2,606 s, 43.0 GiB |

The mark written beforehand was "no set lower than v9". It is missed by
one case in two sets: divisions ("فیصل " while typing: a station in Egypt
that took the Persian spelling from base now comes before Faisalabad) and
fair typeahead v1 (one held-out case from first to second, not read). One
case in 900 and one in 298 are within what chance does between two builds,
but the mark stands as written, so the choice is Brad's:

- **take v10 with both settings**: 69 more of 207 famous lakes, seas,
  capes, mountains and islands answer the thing itself; "Mausoleum at
  Halicarnassus", "Terracotta Warriors", "Lake Victoria", "Lake Baikal",
  "Matterhorn", "Lake Titicaca" become right; two cases one place lower.
- **stay on v9**.

Still open either way: "Cape Horn" (a street first) and "Mount Everest"
(first by 0.001, luck). Not tuned.

What was tried to remove the divisions loss and why it is out, trial area,
first place whole / typed, same draw for all:

| | D (as in v10) | E: English or empty everywhere | M: only where the name join brought the name |
|---|---|---|---|
| 520 in-area cases | 466 / 301 | 466 / 301 | 466 / 301 |
| 166 features | 137 / 94 | 137 / 94 | 137 / 94 |
| held-out 209 features | 146 / 58 | 146 / 58 | 146 / 58 |
| held-out 200 ordinary | 192 / 113 | 192 / 114 | 192 / 113 |
| local names of base features (150) | 138 / 89 | 140 / 85 | 138 / 89 |
| local names taken by places (100) | 84 / 49 | 82 / 45 | 82 / 45 |

A second trial area (a Romance region, Japan) was not made: with M falling
in the first one, nothing is built, and the candidate is unchanged by it.

Check of the candidate where the trial area has nothing: Catalonia and
Kansai, world v9 against world v10 with both settings; seed
`v10-second-area-2026-12-23` and expected numbers written before; first
place, whole / typed 60%:

| 100 cases each | Catalonia v9 | Catalonia v10 | Kansai v9 | Kansai v10 |
|---|---|---|---|---|
| base features by an other, non-English name | 16 / 3 | 97 / 32 | 3 / 10 | 87 / 37 |
| places by a non-English name the join brought | 16 / 6 | 83 / 22 | 7 / 6 | 79 / 38 |
| ordinary places by own name and locality (control) | 98 / 69 | 98 / 69 | 96 / 63 | 96 / 63 |

v10 is lower than v9 in none of the 1,200 questions.

If Brad says yes, the steps (each needs his word; nothing here is done):

1. Make the two settings the default in the code; unit tests and the sets
   once more on world v10.
2. v1 check (53 requests against the baseline).
3. Upload `index-v10` (23 files, 83.62 GB) beside v9 as
   `index-v10-2026-12-16.0/`; compare every object's size. About 8 minutes.
4. Deploy the prototype Worker with `INDEX_PREFIX` on v10. Way back: set it
   to `index-v9-2026-12-16.0/` and deploy; v9's files and lookup objects
   stay.
5. Live checks against the local server (known answers, 160 cases, records
   past 4 GiB, memory), then load v10's two lookup objects (about 12
   minutes).
6. v1 check again, and hourly for a while.

Cost per month for all of v2 at list prices (R2 $0.015 per GB, lookup
objects $0.20 per GB beyond 5 GB; in brackets with R2 at $0.0185 from
2027; v10's lookup objects estimated at v9's 9.5 GB):

| state | bucket | lookup objects | per month |
|---|---|---|---|
| today (v7, diag, v8, v9) | 255.8 GB | 25.7 GB | $7.97 ($8.86) |
| v10 added, nothing removed | 339.4 GB | 35.2 GB | $11.13 ($12.32) |
| v10 added, v7 + diag + test file removed | 246.4 GB | 35.2 GB | $9.74 ($10.60) |
| v10 and v9 only (v8 and v7's lookup objects gone too) | 166.6 GB | 19.1 GB | $5.32 ($5.90) |

All under the $20 limit. The account's Workers Paid base fee is not counted.

The two settings are `PROTO_OTHER_NAME` and `PROTO_TYPO_COMMON_FIRST`, off
unless set; serving v10 would mean making them the default. The sections
below are the record, oldest first.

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

## World build of v10 (on disk only)

Rows of world v9, plus other names from base (89,324 places took names, of
120,535 that share a name and a spot with a small base row), plus
1,450,358 base features by rule D (of 25.5 million named base rows).

| | world v9 | world v10 |
|---|---|---|
| records | 154,294,569 | 155,744,927 (+0.94%) |
| index | 82.97 GB | 83.62 GB (+0.79%) |
| build stage | 2,459 s, peak 39.6 GiB | 2,606 s, peak 43.0 GiB |
| other stages | | name join 171 s, stamping 212 s, names 41 s, pointers 24 s |

The build stage's memory went over the 40 GiB the v9 build was held to.

Marks written before the run: no set lower than v9; the 207 natural
features above v9's 98; index at most 2% larger.

| set (first place) | world v9 | world v10 |
|---|---|---|
| written addresses (397) | 376 | 376 |
| missing house number (100) | 94 | 94 |
| numbered streets, by address (293) | 290 | 290 |
| addresses (900) | 871 | 871 |
| feature in place (1,250) | 1,188 | 1,188 |
| divisions (900) | 871 | **870** |
| places (2,000) | 1,788 | **1,787** |
| fair typeahead v1 (298), first / in five | 155 / 212 | **154** / 212 |
| fair typeahead v2 (199), first / in five | 91 / 125 | 92 / 125 |
| Romance street types, saint towns | | every row equal |
| 207 natural features, whole name, first / in five | 98 / 137 | 148 / 180 |
| the same, typed 60%, first / in five | 39 / 62 | 48 / 83 |

**The first mark is not met**: three sets are one case lower each. The
cases that are not held out, one by one:

- divisions, typeahead "فیصل ": a transport place in Egypt named "فيصل"
  took the Persian spelling from a base row and now matches the typed word
  exactly, ahead of Faisalabad.
- places, typo "Kuka Denpasar": the store "Kyuka" is no longer among the
  answers; "Kuta" hotel first. The index holds more words one letter from
  "kuka"; which one pushed it out was not traced.
- places, typeahead "Punta" (2 to 3, not a first-place loss): the island
  Vir, which has another name starting "Punta".
- fair typeahead v1: one held-out case from 1 to 2, not read.
- fair typeahead v2 gains "santa cr" (the one-word rule), as measured before.

Landmarks outside the trial area, whole name: "Mausoleum at Halicarnassus"
(Bodrum), "Terracotta Warriors" (Xi'an) and "Lake Victoria" now answer the
thing itself. "Lake Baikal" and "Cape Horn" do not: the lake and the cape
are in the index under their local names with the English one as another
name, and a match through another name scores under a business whose own
name is the typed one (the lake is fifth, 0.70 against 0.79). "Mount
Everest" the same. That is a scoring question for names in other
languages, not measured here.

## After the world build: what the misses were, and two query-time settings

A correction first. The probe that said "Lake Baikal" was still wrong on
v10 asked for three answers. The lake is first when ten are asked for, as
the sets and the explore page do. The cause is below.

**Why a famous feature matched through another name was missed.** Two
separate things:

1. Before records are read, candidates are ordered on what the index entry
   holds; one whose name has exactly as many words as were typed is read
   first. For a record with many names the entry keeps the shortest length
   among the names holding the word, so "озеро Байкал" (with a one-word
   name somewhere among its 31) is not read with the exact ones, and with
   few answers asked for it is never read.
2. In scoring, the first other name counts like the own name (it is meant
   to be the English one); any further one costs 0.08, and 0.20 while
   typing. The base projection and the name join do not put English first,
   so which name is free is chance.

**Mount Everest**: admitted by rule D, class peak, prominence 165 (a point
has no size, so no 130 for "at least 2 km"; 87 other names give the 135).
It is 29th of 40: 0.847 = 0.83 for an exact name + 0.097 prominence - 0.08
for "another name", under streets and parks named Mount Everest (0.86 to
0.93). **Cape Horn**: "Cabo de Hornos", prominence 105 (a point, 5 other
names), 0.812, 38th.

**"Kuka Denpasar"**: 237 words in v9 are one letter from "kuka"; v10 adds
about 80 new ones from base names (kukja, kjuka, kukca, kōka ...). The
rare ones (in at most 24 names) are fetched by dictionary block, rarest
first, at most 96 blocks. "Kyuka" (18 names) was inside the 96 in v9 and
is outside in v10.

**"فیصل "**: the name join gave a station in Egypt the Persian spelling as
its first other name, the slot that counts like an own name.

Two settings, both at query time on the world v10 index, expected numbers
written before each run:

- `PROTO_OTHER_NAME=1`: a base feature of prominence 150 or more, typeahead
  off, matched in full by one of its other names, pays no penalty, and is
  read with the exact-length candidates.
- `PROTO_TYPO_COMMON_FIRST=1`: of the rare words one edit away, the commoner
  first when they fill more than 96 blocks.

| first place | world v9 | v10 | + other name | + typo order |
|---|---|---|---|---|
| written addresses (397) | 376 | 376 | 376 | 376 |
| missing house number (100) | 94 | 94 | 94 | 94 |
| numbered streets, by address (293) | 290 | 290 | 290 | 290 |
| addresses (900) | 871 | 871 | 871 | 871 |
| feature in place (1,250) | 1,188 | 1,188 | 1,188 | 1,188 |
| divisions (900) | 871 | 870 | 870 | **870** |
| places (2,000) | 1,788 | 1,787 | 1,787 | 1,788 |
| fair typeahead v1 (298) | 155 | 154 | 154 | **154** |
| fair typeahead v2 (199) | 91 | 92 | 92 | 92 |
| Romance, saint towns | | equal | equal | equal |
| 207 natural features, whole | 98 | 148 | 167 | 167 |
| the same, in five | 137 | 180 | 191 | 191 |
| the same, typed 60% | 39 | 48 | 48 | 48 |

Both ran as expected, except that the features gained more than the 150
to 156 written down. Landmarks with three answers asked for: Lake Baikal
first; Mount Everest first by 0.001; Cape Horn still a street.

Latency, 600 queries of five sets, three rounds in alternating pairs,
load average about 3 to 7 (a France import with 8 cores was running): v10
p50 0.80 ms, p95 3.48; with both settings p50 0.80, p95 3.43; paired
difference +0.02 ms mean. Storage reads per query 44.0 and 44.0. On the
Worker, time follows reads.

Still under v9 after both: divisions by one ("فیصل ") and fair typeahead
v1 by one (a held-out case, not read). Neither can be reached at query
time. What an index change would be, not built:

- The first other name is the English one or stays empty, in the base
  projection and in the name join. That removes the "فیصل" loss at its
  cause and makes the English name of a base feature count without the
  query rule's guess.
- Weight for a famous point: Everest wins by 0.001 and Cape Horn does
  not. Base carries no measure of fame for a cape with five names; no
  rule proposed.

## "English or empty" in the trial area (index E), before any world build

Both scripts now put the English name in the first other-name slot or leave
it empty. Trial-area index E against rule D's index, same binary, both
query settings on. Expected numbers were written first: old sets equal;
a new local-name set lower by 0 to 6 whole and 0 to 10 typed, of 250.

The local-name set (seed `v11-local-names-2026-12-23`): 150 base features
asked by one of their other names that is not English, and 100 places
asked by a non-English name they took from base.

| first place, whole / typed 60% | v9 | D | E |
|---|---|---|---|
| 520 in-area cases | 466 / 301 | 466 / 301 | 466 / 301 |
| 166 features | 116 / 84 | 137 / 94 | 137 / 94 |
| held-out 209 features | 75 / 44 | 146 / 58 | 146 / 58 |
| held-out 200 ordinary | 192 / 113 | 192 / 113 | 192 / 114 |
| local names of base features (150) | 59 / 46 | 138 / 89 | 140 / 85 |
| local names taken by places (100) | 15 / 4 | 84 / 49 | 82 / 45 |

As expected in size, and it is a fall: the local-name sets lose 4 typed
each and the places 2 whole (the features gain 2 whole). Typed losses are
the 0.20 a non-first other name costs while typing ("Juliette He", "Göhl",
"Rijste", "Dolto", "Sint-Fil", "Waterval van", "Gand-Saint"); three of the
whole-name "losses" are another record that really has the typed name
(a peak named Teufelsberg, a street named Lambertusplatz, the sea
"Waddenzee / Wattenmeer"). The world build was not started.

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
