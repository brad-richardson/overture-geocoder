# A house number that is not there, and addresses as people write them (2026-12-22)

Prototype only (`crates/geocoder-proto`, Worker `geocoder-v2-proto`, index
v8). Two changes, both on the query side, both with a switch:
`stand_in=0` and `written=0` give the behaviour before.

## 1. A house number the street does not have

"98765 SW 102ND ST MIAMI FL" gave nothing after 881 reads. The street's
address record was found in the first pass, its house numbers were read,
98765 was not among them, and the record was thrown away. The road of that
name is stamped Kendall, not Miami (the postal town differs from the
division), so no road stood in either.

**Change.** When an address street matches the name and the town and its
numbers have been read without finding the one asked for, the street itself
is the answer: `feature_type: "street"`, the street's name, town and centre
point, `id: null` (a street known only from its addresses has no GERS id).
It scores 0.22 under where the address would have (a road standing in
scores 0.20 under), so a real address always comes first, and a road of the
same name in the same town usually comes just before it. Several address records of
one street in one town (one per postcode) are offered once. Not in the pass
that ignores the town, and not when no town was given.

The Miami query now: `SW 102ND ST`, street, MIAMI, strict pass, 26 reads,
0.9 s live (before: nothing, 881 reads, 8.3 s).

**New set**, `benchmarks/missing-house-number-cases-v1.json`
(`scripts/proto_make_missing_number_cases.py`): 100 cases, a real address
street and its town from 10 countries (US 20, BR, FR, DE, IT, ES 10 each,
AU, MX, CA 8 each, NL 6), with a number past the end of the street, in the
country's order. 68 looked-at, 32 held out.

| | before | after |
|---|---|---|
| top answer is that street, same name as the address data (the set's score) | 52 | 89 |
| looked-at / held-out | 35 of 68 / 17 of 32 | 61 of 68 / 28 of 32 |
| top answer is a street within the spread of that street's addresses, whatever its spelling | 61 | 94 |
| nothing returned | 25 | 0 |
| reads per query, p50 / p95 | 26 / 776 | 20 / 31 |

The two scores differ because a road ("Tamarack Avenue") answering for the
address data's "Tamarack AVE" is right but not the same name. The six
remaining misses by the second score: two towns with several streets of
one name (Caserta, Morelia), one address on another street that scored
above the street ("40 Lieu-Dit Charniac Louignac"), and three in the
held-out part, not read.

## 2. Addresses as people write them, outside the US

**The set**, `benchmarks/written-address-cases-v1.json`
(`scripts/proto_make_written_address_cases.py`, scored by
`scripts/proto_score_written.py`): 397 cases, 40 each for Germany, France,
the UK, Spain, Italy, the Netherlands, Brazil, Mexico and Japan, 37 for
Australia. 273 looked-at, 124 held out.

How it is made: real Overture addresses are sampled; each is first asked
for as the data stores it (street, number, town), and only those found that
way are kept. Each kept address is then written one other way, by a rule.
So a miss is a miss of the written form, not of the data. Right at rank 1
means: the expected record, or an address within 50 m carrying the same
house number (a unit of the same building counts).

Three things about the data that shape the set:

- **The UK has no addresses in Overture.** Its 40 cases are streets with
  their town; ten of them carry a house number and expect the street.
- **Postcodes** are in the source for FR, ES, NL, BR, MX, AU and a fifth of
  DE; none for IT and JP. The index stores none.
- How many sampled addresses were found as stored, before any rule: FR 40
  of 40, NL 40 of 42, MX 40 of 44, BR 40 of 59, ES 40 of 90, DE 40 of 111,
  IT 40 of 131, JP 40 of 205, AU 37 of 600. The low ones are mostly
  addresses with units, picked first because unit cases are rare (the
  search returns the building, not the unit asked for), so these are not
  rates of the data; but they are a second thing to look at (section 4).

### Failures by kind and country, before

Failures / cases, all 397 (looked-at and held-out together).

| kind | DE | FR | GB | ES | IT | NL | BR | MX | JP | AU | all |
|---|---|---|---|---|---|---|---|---|---|---|---|
| short street type (Str., Av., C/, R., V.le, Rd) | 4/4 | 5/5 | 3/10 | 4/4 | 6/6 | 5/5 | 4/4 | 4/4 | | 1/5 | 36/47 |
| postcode, no town | 4/4 | 2/4 | | 4/4 | | 3/5 | 0/4 | 4/4 | | 3/5 | 20/30 |
| saint short or long (S., Sta., St) | 0/2 | 0/5 | | 4/4 | 5/6 | 1/2 | 2/5 | 4/4 | | 0/2 | 16/30 |
| number with bis, ter or a letter, written apart or short | 0/4 | 5/5 | | | | 3/4 | | 3/4 | | 5/5 | 16/22 |
| postcode and town | 3/4 | 1/4 | | 3/4 | | 2/5 | 0/4 | 0/4 | | 0/5 | 9/30 |
| unit (12b, 19/A, 66-A) | 1/2 | | | 4/4 | 4/4 | | | | | | 9/10 |
| Japanese: 3丁目 for 三丁目 | | | | | | | | | 7/7 | | 7/7 |
| Japanese: 1番地9 for 1-9 | | | | | | | | | 7/7 | | 7/7 |
| Japanese: no prefecture, one piece | | | | | | | | | 7/7 | | 7/7 |
| Japanese: large to small, one piece | | | | | | | | | 6/6 | | 6/6 |
| Japanese: full-width digits, one piece | | | | | | | | | 6/6 | | 6/6 |
| country name added | 0/4 | 0/4 | 0/10 | 0/4 | 0/6 | 0/5 | 0/4 | 2/4 | | 0/5 | 2/46 |
| umlaut as ae, oe, ue | 1/4 | | | | | | | | | | 1/4 |
| accents left off | 0/4 | 0/5 | | 0/4 | 0/6 | 0/5 | 0/5 | 0/4 | | | 0/33 |
| number on the other side of the street | 0/4 | 0/4 | | 0/4 | 0/6 | 0/5 | 0/4 | 0/4 | | 0/5 | 0/36 |
| lower case, no comma | 0/4 | 0/4 | 0/10 | 0/4 | 0/6 | 0/4 | 0/5 | 0/4 | | 0/5 | 0/46 |
| street type left out (Calle, Rua) | | | | 0/4 | | | 0/5 | 0/4 | | | 0/13 |
| house number on a UK street | | | 0/10 | | | | | | | | 0/10 |
| Japanese: small to large with spaces | | | | | | | | | 0/7 | | 0/7 |
| **by country** | 13/40 | 13/40 | 3/40 | 19/40 | 15/40 | 14/40 | 6/40 | 17/40 | 33/40 | 9/37 | **142/397** |

Before: 255 of 397 right (64%); looked-at 183 of 273, held-out 72 of 124.

What already worked: accents, case, commas, the number on either side, the
street type left out, the country name, and a postcode after the town.

### What was changed (query side, `crates/geocoder-proto/src/written.rs`)

1. **Short street types.** A reading of the query is also tried with a
   short form written out as the index has it: Str. (and "…str.") to
   Straße or straat, Av./Avda., Bd, Ch., Rte, Imp., All., C/ and Cl., Pza.,
   Ctra., Pso., R., Tv., Al., Rod., Estr., V., P.zza, C.so, V.le, L.go,
   Priv., Cda. At most five extra readings; a reading made this way scores
   0.05 lower, as the numbered-street ones do.
2. **Saint.** S. to San, Santa, São or Santo; Sta., Sto., Ste. In the
   street and in the town.
3. **House numbers.** The word after a number is tried as part of it
   ("8 BIS", "32 d", "106-D"). "5B" finds "5bis" and the reverse (also T /
   ter, Q / quater). "12b" finds number 12, unit b.
4. **A postcode before the town** is left out of the query ("…87a, 24161
   Altenholz", "26bis Rue Gambetta, 77230 Saint-Mard", "20, 4564 CG Sint
   Jansteen"): only a 4 or 5 digit word that is neither first nor last and
   comes straight after the house number or a comma, so "Rue du 8 Mai
   1945" and "Rua 15 de Novembro 1500" stay whole.
5. **Japanese.** An address in one piece, large to small
   ("兵庫県西宮市里中町3丁目6番地5"), is turned into the order the index
   finds ("里中町三丁目6-5 西宮市 兵庫県"): full-width digits and dashes
   made plain, 3丁目 to 三丁目, 番地 / 番 / 号 to dashes, then cut after the
   prefecture (都道府県) and after the town (市, with its ward 区; or 郡 …
   町/村; or a Tokyo ward).

### After

| kind | DE | FR | GB | ES | IT | NL | BR | MX | JP | AU | all |
|---|---|---|---|---|---|---|---|---|---|---|---|
| postcode, no town | 4/4 | 2/4 | | 4/4 | | 3/5 | 0/4 | 4/4 | | 3/5 | 20/30 |
| short street type | 0/4 | 0/5 | 3/10 | 0/4 | 0/6 | 0/5 | 0/4 | 0/4 | | 1/5 | 4/47 |
| country name added | 0/4 | 0/4 | 0/10 | 0/4 | 0/6 | 0/5 | 0/4 | 2/4 | | 0/5 | 2/46 |
| saint short or long | 0/2 | 0/5 | | 0/4 | 0/6 | 1/2 | 0/5 | 0/4 | | 0/2 | 1/30 |
| umlaut as ae, oe, ue | 1/4 | | | | | | | | | | 1/4 |
| unit | 0/2 | | | 0/4 | 1/4 | | | | | | 1/10 |
| every other kind | | | | | | | | | | | 0/230 |
| **by country** | 5/40 | 2/40 | 3/40 | 4/40 | 1/40 | 4/40 | 0/40 | 6/40 | 0/40 | 4/37 | **29/397** |

After: 368 of 397 right (93%); looked-at 254 of 273, held-out 114 of 124.
113 gained, none lost.

### Not solved

- **Postcode with no town** (20 of the 29 left). The index has no
  postcodes; with the postcode as the only place word there is nothing to
  place the street by. This is the main thing the next index should store.
- "St." for Sint or Sankt, and "Guetersloh" for Gütersloh: both could be
  tried on the query side, but "st" is in most English street queries and
  "ue" in "avenue", so every such query would pay for readings that find
  nothing. Better stored in the index.
- Three UK streets written short and one Australian: all four are in the
  held-out part, so not read.
- "México" after a five-word town, twice ("San Nicolás de los Garza,
  México"): the place may be five words long at most, and this is six.
  Raising the limit adds readings to every long query; not done.
- A unit written "1 1" is read as number 11.
- The result's name shows a Japanese number without its dash ("里中町三丁目
  65" for 6-5): the house-number table stores numbers without punctuation.

## 3. The other sets

Local, v8 index, before (the code deployed until today) and after (both
changes on). Every case of every older set has the same rank before and
after.

| set | cases | rank 1 before | after | lost | reads p50 / p95 before | after |
|---|---|---|---|---|---|---|
| written addresses (new) | 397 | 255 | 368 | 0 | 25 / 525 | 23 / 318 |
| missing house number (new) | 100 | 52 | 89 | 0 | 26 / 776 | 20 / 31 |
| numbered streets | 293 | 292 | 292 | 0 | 32 / 58 | 34 / 57 |
| addresses | 900 | 883 | 883 | 0 | 21 / 36 | 21 / 38 |
| feature in place | 1,250 | 1,188 | 1,188 | 0 | 16 / 63 | 16 / 63 |
| divisions | 900 | 867 | 867 | 0 | 8 / 30 | 8 / 30 |
| places | 2,000 | 1,787 | 1,787 | 0 | 16 / 142 | 16 / 142 |

One case was lost on the way and repaired before this table: the postcode
rule first took "1522" out of "Calle Bilbao Pp3/Pib 1522, Ponferrada",
because the word before it holds a digit. The rule now wants the word
before to begin with a digit, as a house number does.

A fault found on the way: the postcode rule cut a word by bytes and failed
on a six-byte word with an accent ("Colón,"), which stopped the local
server. Fixed, with a test that runs every piece of 15 awkward queries
through every function of the module. In the Worker this would have been a
failed request, so it is worth knowing that the sets alone did not catch
it at once: the first run did, the unit tests had not.

## 4. For the next index (item 4 of the list takes this up)

- Postcodes: on the address street, searchable as a place word.
- One canonical form of a numbered street (5 / 5th / Fifth) and of the
  street types of each language, folded when the index is built, so the
  query needs no extra readings.
- Sankt / Sint / San / Santa / São with their short forms, and ä / ae.
- House numbers with their punctuation kept for display.
- Units: an address with units is found as its building; the unit asked
  for is not returned.
- The UK: no addresses in Overture at all.

## The live run (added when it finished)

All seven sets against the deployed prototype (Worker version ced5d87d,
index v8), 0.6 s apart, compared case by case with the local run of the
same code. No case differs in rank in any set, and no request failed.

| Set | Cases | First, local | First, live | Worker ms p50 / p95 / max |
|---|---|---|---|---|
| Written addresses | 397 | 368 | 368 | 679 / 4,283 / 8,467 |
| Missing house number | 100 | 89 | 89 | 697 / 1,134 / 2,993 |
| Numbered streets | 293 | 292 | 292 | 616 / 1,250 / 3,926 |
| Addresses | 900 | 883 | 883 | 663 / 1,156 / 5,336 |
| Feature in place | 1,250 | 1,188 | 1,188 | 647 / 1,854 / 8,476 |
| Divisions | 900 | 867 | 867 | 362 / 1,338 / 2,912 |
| Places | 2,000 | 1,787 | 1,787 | 819 / 2,468 / 6,014 |

(Written addresses: 368 by the set's own scorer, live as local.)

