# v2 prototype: the misses sorted, and what was fixed

Date: 2026-12-22. Prototype only (`geocoder-v2-proto`, branch
`v2/local-iteration`). Local runs against the planet index; the same code is
deployed.

## How the test was kept honest

Each of the four sets was split by a hash of the case id: 70% looked at, 30%
held out. Only looked-at misses were read. One exception, made before the
split existed: 30 division misses were read to pick examples for the
comparison page, about a third of them from what became the held-out part.
A change was kept only if no set lost overall.

## The weakest set: all 157 looked-at misses, sorted

`forward-eval-cases-v2`, 2,000 places drawn from Overture, 88.4% rank-1 at the
start. 1,374 cases looked at, 157 missed.

| Cause | Count | Three examples (query → what came first) | Fixed now |
|---|---|---|---|
| Check asks for more than the query says: typeahead answer already in the top five, which is the test's own bar | 55 | "Quali" → another "Quality Health Care…" 27 m away; "Kir" → Kirchgasse; "カップジュビ" → the building of the same shop | 0 |
| Check: typeahead prefix too short to single out one place | 28 | "Flo" → Florida; "Ker" → Kersey (the town); "Pizza" in Vienna → Pizza John | 0 |
| Check: another branch of the same name in the same town | 19 | "Metro by T-Mobile Miami"; "Petrol Ofisi Yunusemre"; "PSBank Manila" | 0 |
| Check: a street of the same name in the same town | 1 | "Svatosska" → the street Svatošská | 0 |
| Overture data: the same place twice within 1 km | 19 | "บ้านเพื่อนเดินทาง-กาแฟสด เชียงราย" (8 m apart); "Résidence-Foyer … Chateau Roueg Annemasse" (33 m); "Mac Donalds South Africa-Hamilton branch" (64 m) | 1 |
| Ours, typos: one wrong letter not recovered | 10 | "Hotel Bircks Delhi" → nothing; "Hytco Moss Point" → nothing; "Kani Traders Bengaluru" → towns called Kani | 5 |
| Ours, ranking: a differently written name elsewhere came first | 5 | "U-Can-Tan" → "U Can Tan"; "Lira Cafe" → "Lira Café"; "Mélo'photo" → "Mélophoto" | 5 |
| Ours, ranking: part of the name read as a town, so a shorter name won | 7 | "Ogrodowa Lublin" → the street Ogrodowa; "Renault Reynosa" → a building "Renault"; "Kite Beach, Umm Al Quwain" → the street Kite Beach | 0 |
| Ours, ranking: a far or wrong-town answer beat the near one | 5 | "Aral" near Luxembourg → a city in China; "Accurate Security Nepean" → the one in Ottawa; "Fix Au" near Melbourne → "Fix" in Sydney | 0 |
| Ours, ranking: typed words start the name but others came first | 2 | "Ocean Pa" → "Vinhomes Ocean Park 2"; "Clean an" → "Anava Clean" | 0 |
| Ours, parsing: Thai or Khmer text without word breaks | 3 | "ป่อเต็กตึ้ง จุ"; "តែ ជី"; "ยิ่งเจริญ ภู" | 0 |
| Ours, parsing: letters with dots, a repeated word | 2 | "G.a.m.o" → towns called Gamo; "Daniel Sánchez Sánchez" → other Daniel Sánchez | 0 |
| Ours: no answer at all | 1 | "Barre" (typeahead, Perth) | 0 |
| Missing from Overture | 0 | every case was drawn from Overture | |

Two thirds of the misses (103) are the check, not the geocoder; 19 are
Overture's; 35 were ours, of which 11 are fixed. The two Overture groups are
written up privately in `~/dev/reviews/overture-geocoding-gaps-2026-12-22/`
(notes 5 to 7).

## What was changed, one cause at a time

Rank-1 counts, all four sets, before → after each change. "Held-out" is the
30% never looked at.

| Change | Addresses | Feature-in-place | Divisions | Places | Held-out, all sets |
|---|---|---|---|---|---|
| Start | 879 | 1185 | 854 | 1768 | 1398 |
| Prefer the name written as typed (accents, punctuation) | 879 | 1188 | 855 | 1776 | 1401 |
| Typo pass also reads the commonest words one letter away | 879 | 1188 | 855 | 1782 | 1403 |
| After a failed exact pass, also look around the town's own records | 879 | 1188 | 855 | 1784 | 1404 |
| Divisions answering the whole query get their own finalist slots ("Central African Republic") | 879 | 1188 | 859 | 1784 | 1405 |
| A prominent division whose name is the whole query beats the city inside it ("Volgograd Oblast") | 879 | 1188 | 863 | 1784 | 1405 |
| A prominent city beats the region of the same name for a bare name ("Setif") | 879 | 1188 | 866 | 1784 | 1405 |
| Compass words tried both ways ("ave nw" / "Avenue Northwest") | 879 | 1188 | 866 | 1784 | 1405 |
| Exact names of countries, regions and large towns answered from the lookup object | 879 | 1188 | 867 | 1784 | 1405 |
| **End** | **879 / 900 (97.7%)** | **1188 / 1250 (95.0%)** | **867 / 900 (96.3%)** | **1784 / 2000 (89.2%)** | **1405 / 1510 (93.0%)** |

No set lost at any step. Held-out part: 1398 → 1405 of 1510 (92.6% → 93.0%),
against 3288 → 3313 of 3540 on the looked-at part (92.9% → 93.6%), so the
gain is not only on what was read. Top-10: divisions 885 → 890, places 1937 →
1945, the other two unchanged.

Three intermediate versions were dropped or changed because a set lost: the
written-as-typed preference first cost one held-out division case (fixed by
applying it to alternate names too) and one typeahead case (fixed by leaving
it off while a word is being typed); the city-over-region preference first
undid "Volgograd Oblast" (fixed by applying it to bare names only).

## Asked for by name

| Query | Before | Now | Cause |
|---|---|---|---|
| Central African Republic | a street in South Africa; the country not listed | the country | every division slot went to regions called "Central" read as being in "African Republic" |
| Cesar Department | a business of that name | the region Cesar | same |
| Volgograd Oblast, Ivanovo Oblast, Kirkuk Governorate | the city | the region | the city inside a region named in the query outscored the region itself |
| Ruse, Setif, Bechar | the region | the city | region and city of one name tied on size |
| 1600 pennsylvania ave nw washington dc | nothing | the address | the street is "Pennsylvania Avenue Northwest" in the address data; "nw" was not tried as "northwest" |
| tokyo tower | restaurants in Salt Lake City and Germany | unchanged | Overture's place record for the tower has only its Japanese name (private note 6). Fixable at index build from the building's names; needs a rebuild |

## Left for later, in order of how many answers they cost

1. Typos in a name followed by a town ("Kani Traders Bengaluru", "Hytco Moss
   Point"): the word that was meant is neither among the rarest nor the
   commonest neighbours. The fix is to store each neighbour word's signature
   in the typo file, so candidates from the other words can be checked
   against it; needs that 3 GB file rebuilt and reloaded into the object.
2. Part of the name read as a town ("Ogrodowa Lublin"): a judgement call
   between the street in the town and a place whose whole name is the query.
3. Typeahead: unfinished words are not completed unless typeahead is switched
   on ("san franc", "Wollongo" work with it; "Marrak" does not).
4. Thai and Khmer prefixes.
