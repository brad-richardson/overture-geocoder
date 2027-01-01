# Index v9 on a trial area, against v8 cut to the same area (2026-12-22)

Index v9 is the next index of `2026-12-22-v2-next-index-plan.md`, items 7,
1, 2, 3 and 5. It is built here on a small area only. Nothing was uploaded
or deployed; the full build is not done.

## What v9 is

| item | what | how it is stored |
|---|---|---|
| 7 | tables in memory under 40 MB | record offsets and the cell index as two-byte steps with a full value every 64; the dictionary's index held as the bytes of its file |
| 1 | postcodes | a street's postcodes as search words on its record (the field a place has its brand in); one place row per postcode (kind `postcode`); each house-number row says which postcode it is under |
| 2 | one stored form | in the tokenizer, for records and queries alike: `5th`, `Fifth`, `05TH` are `5`; `Twenty-First` is `21`; `straat`, `str`, `sankt`, `sint`, `sainte` are `st`; `Herderstraße`, `Herderstr.` are `herderstr`; the short and long forms of the street types of `written.rs` are one word; `Müller` is also stored as `mueller` |
| 3 | numbers as written | the house-number row keeps the source's spelling where it is more than letters and digits (`171-40`, `12 bis`) |
| 5 | the street behind a missing number | the address street's block pointer carries the id of the nearest road of the same name within 5 km |

Three things differ from the plan, each for a reason found while building:

- A postcode is not a place that scopes a search by its extent, as a town
  is. A street's middle point is rarely inside a postcode's box (a Dutch
  postcode is twenty houses of a long street), so nothing was found that
  way. The postcode is a word of the street instead: "street, postcode" is
  the name and the postcode together, and is driven from the postcode's
  list, which is short. This is the plan's "one posting per street and
  postcode pair"; the place row is only for a postcode typed alone.
- San, Santa and São are not joined with St. It would take the word "san"
  out of every Spanish, Italian and Portuguese name as a selective word,
  and the trial area cannot show what that costs. `Sta.`/`Sto.` are joined
  with Santa/Santo, and the positional `S.` stays a query-side reading.
- ä/ae is one-sided: a record with ä, ö or ü is also stored with ae, oe,
  ue. The query is not folded, so "queen" does not become "quen".

An older index is read as before: the new code answers the planet v8 index
byte for byte as the old code did, on all seven sets (5,840 cases: 0
answers differ, 0 cases with more or fewer reads).

## Item 7: the memory figure

Measured by the allocator of the local server on the planet v8 files, with
the two tables converted:

| | plain (v8) | compact |
|---|---|---|
| held after loading | 41.8 MB | 34.9 MB |
| the most held while loading | 52.4 MB | 37.1 MB |

By part, compact: dictionary index 6.3, cells 5.9 (was 11.2), record
offsets 5.0 (was 19.0), area filter 9.9, typo index 4.7, skip tables 2.1,
the rest 1.0.

The Worker's own figure for the compact form is not measured. Its 81 MB
for v8 is the high-water mark of its whole memory: everything held at
once while loading, which a Worker never gives back. What it will show
depends on the most held while loading (here 37.1 MB of allocations
where the plain form took 52.4) plus what the runtime and a query take.
Reading it needs the two converted files (11 MB) in the bucket and one
deploy of the prototype; neither was done.

For v9 at planet size the tables grow with the dictionary and the typo
index (see the estimate): about 37 MB.

## The trial area

Two boxes cut from the planet rows by each record's point:

- 3.3 to 9.5 east, 50.3 to 53.6 north: the Netherlands, North
  Rhine-Westphalia, and with them Belgium's north, Lower Saxony's west and
  a strip of France;
- 79.8 to 71.8 west, 40.45 to 45.05 north: New York state, with parts of
  New Jersey, Pennsylvania, New England, Ontario and Quebec.

9.27 million records in v8 (6.33 million places, 1.34 million roads,
1.13 million address streets, 0.42 million buildings, 61 thousand
divisions), 36.9 million addresses. Address streets whose addresses
straddle a box edge (26 thousand, 2.3%) are left out of both indexes, so
both hold the same streets.

v9 adds 616,956 postcode rows (the Netherlands 466 thousand, Canada 147
thousand). 793,599 of the 1,128,076 address streets have a postcode;
1,028,327 (91%) were tied to a road of the same name.

The whole v9 build of the area, from sorted addresses and the v8 rows to
a finished index, is one command (`scripts/proto_build_v9.sh`): 99
seconds, 4.4 GB at its peak, one thread. Run twice it gives the same
files but for `locality.bin` (the same rows, ties in another order; so
it was before).

## Size on disk by part

| file | v8 area (MB) | v9 area (MB) | change |
|---|---|---|---|
| records.bin | 1,683 | 1,793 | +7% |
| postings.bin | 1,445 | 1,593 | +10% |
| numbers.bin | 1,074 | 1,130 | +5% |
| fuzzy.bin (typo file) | 571 | 746 | +31% |
| terms-inline.dict | 179 | 240 | +34% |
| terms.dict | 47 | 62 | +33% |
| pointers.bin | 18 | 18 | 0 |
| areas.bin, names.bin, locality.bin | 5.3 | 5.3 | 0 |
| tables held in memory (all `.idx`, filter, skips) | 2.5 on disk | 1.6 on disk | |
| all | 5,025 | 5,588 | +11% |

Built a third way (v9's rows, v8's word forms) to tell the two causes
apart: of the 563 MB, about 470 MB is the postcodes and road ids, about
95 MB is the one stored form. The typo file and the dictionary grow
because 617 thousand postcodes are new words, each with its rows in the
typo file. A postcode does not need typo correction (it would be
"corrected" to another postcode); leaving postcodes out of the typo file
would take back most of that growth. Not done here, because it is a
change of behaviour that no set measures.

## Memory of the tables (trial area)

| | v8 area | v9 area |
|---|---|---|
| held after loading | 1.5 MB | 1.9 MB |
| the most held while loading | 3.0 MB | 2.3 MB |

## Reads and answers: the seven sets' cases inside the area

520 of the 5,840 cases have their expected point in the area. Local
server, typeahead off, cache off. "First" is the set's own score.

| set | cases | first v8 → v9 | in ten | reads p50/p95 v8 → v9 | mean reads | rounds p50/p95 |
|---|---|---|---|---|---|---|
| written addresses | 61 | 55 → 59 | 60 → 61 | 12/200 → 11/94 | 45.9 → 20.6 | 4/10 → 4/6 |
| missing house number | 10 | 10 → 10 | 10 → 10 | 11/19 → 12/19 | 11.2 → 11.3 | 4/6 → 4/6 |
| numbered streets | 60 | 59 → 30 (see below: 59 → 59 by address) | 59 → 30 | 26/64 → 25/65 | 39.0 → 32.7 | 5/11 → 5/10 |
| addresses | 97 | 93 → 93 | 94 → 94 | 16/30 → 16/33 | 20.7 → 22.6 | 4/5 → 4/6 |
| feature in place | 143 | 138 → 138 | 141 → 141 | 12/277 → 12/276 | 46.3 → 45.5 | 3/8 → 3/8 |
| divisions | 21 | 21 → 21 | 21 → 21 | 16/25 → 16/25 | 14.9 → 15.0 | 4/6 → 4/6 |
| places | 128 | 118 → 118 | 127 → 127 | 11/96 → 11/94 | 24.3 → 24.5 | 3/7 → 3/7 |

Case by case:

- **Written addresses**: four gained, none lost. "Johanna van Brabantlaan
  3, 5491CA", "Sint Servatiusweg 43, 6227TP", "Samuël Leviestraat 10,
  9351BM" (a postcode and no town: the address is now first in the
  strict pass with 10 to 13 reads, where v8 ran all its passes, 192 to
  303 reads, and returned a street elsewhere) and "Raadhuisplein 4, St.
  Odiliënberg" (Sint and St. are one word: 265 reads → 12).
- **Numbered streets**: the set's score falls from 59 to 30, and in all
  29 the first answer is the same address as in v8: the same id and the
  same point. What changed is the name shown. Queens writes its numbers
  with a hyphen and v9 shows them so ("171-40 105 AVE" for the query
  "17140 105th Avenue New York NY"), where v8 showed "17140 105 AVE"; the
  set expects the name as v8 showed it. Scored by the address returned
  first, 59 → 59. The 29 by query:
  17140 105th Avenue; 2266 28th Street; 1921 22nd Drive; 3236 96th
  Street; 25974 148th Drive; 21240 113th Avenue; 19642 Forty-Fourth
  Avenue; 9502 69th Avenue; 8109 101st Avenue; 16015 98th Street; 10917
  120th Street; 3340 127th Place; 6150 146th Place; 13709 173rd Street;
  6929 Sixty-Fifth Drive; 9507 70th Avenue; 11465 177th Street; 16437
  108th Drive; 4829 188th Street; 22223 100th Road; 9109 164th Avenue;
  8931 145th Street; 19011 114th Drive; 21843 133rd Road; 8569 67th Road;
  1138 44th Road; 7807 19th Drive; 12510 107th Avenue; 11148 132nd Street
  (all "New York"). Before v9 goes anywhere the set's expected names for
  hyphenated numbers have to be drawn again, or the score taken by id.
- **Missing house number**: the same streets first. Two that v8 returned
  with no id ("418 Colony Drive Essex, North Caldwell Borough NJ", "Zum
  Tenterling 48 Polle, Flecken") now carry the road's id.
- **Addresses, feature in place, divisions, places**: no first answer
  differs in any case.

So no first place is lost to another answer. One score is lost to a
change of spelling that was asked for.

Reads:

- Written addresses cost less than half (mean 45.9 → 20.6): the postcode
  cases no longer run all four passes.
- Numbered streets save less than the plan said. The plan expected p50
  from 34 towards 21; here p50 is 26 → 25 and the mean 39.0 → 32.7. The
  other spellings of a numbered street were already asked for in the same
  round, so removing them takes away lookups (dictionary reads 737 → 620
  over the 60 cases), not rounds. Most of what a numbered query reads is
  not the spellings: it is the place words and the record and
  house-number reads.
- Addresses cost a little more (mean 20.7 → 22.6). One case is most of
  it: "31 Sycamore Way Morris, Mount Arlington Borough NJ 07856" finds
  nothing in either index and its typo pass reads more in v9 (400 → 556).
  Without it the mean is 16.8 → 17.1.
- One numbered case reads 30 more ("307 West 90th Street, New York, NY",
  26 → 56, same answer): with one stored form the words "90 st new york
  ny" also read as a place, and the streets called "West…" there are
  tried.

## Item 6: counted, not built

The two fair typeahead sets hold 140 landmarks. A Wikidata id on a
feature of the base theme (the admitted classes held locally) or on a
division reaches 32 of them (24 through the base theme, 13 through
divisions, 5 through both). The water features of the base theme are not
held locally; by their names they could add about five.

A tie that reaches under a quarter of the well-known places cannot carry
their ranking, so item 6 is not built as planned. What would reach the
others is a join from Wikidata's own coordinates and names to the place
and building records, which is a different piece of work with its own
source and its own check; it stays in the plan as an open item.

## Estimate for the whole world

From the trial, scaled by what drives each part (2.62 million postcodes,
19.8 million street and postcode pairs, 17.4 million address streets,
430.8 million addresses; the one stored form by the trial's share of
postings and words, which is high for the world because the area is Dutch
and German):

| part | v8 (GB) | v9 (GB) | from |
|---|---|---|---|
| records.bin | 27.4 | about 28.5 | postcode rows 0.2, postcodes on streets 0.15, road ids 0.6, measured overhead |
| postings.bin | 30.2 | about 31.9 | 31 million postings for postcodes, 28 million for the one stored form |
| numbers.bin | 12.8 | about 13.4 | +5% as in the trial |
| fuzzy.bin | 4.8 | about 5.6 | 2.65 million postcode words and 1.4 million new forms |
| dictionaries | 3.9 | about 4.4 | the same words |
| the rest | 0.7 | 0.7 | |
| all | 79.8 | about 84.5 | |

The plan said +2.5 to 3 GB; it is nearer +4.7 GB. The difference is the
road id kept as text on the record and the postcodes in the typo file.
Leaving postcodes out of the typo file would make it about +4.1 GB.

- **Tables in memory**: about 37 MB (34.9 for v8's data, plus the growth
  of the dictionary index and the typo index).
- **R2**: 84.5 GB at $0.015 a GB is $1.27 a month, against $1.20 for v8.
  While both are kept, $2.47. The lookup object grows with the dictionary
  from 8.9 GB to about 10 GB.
- **Build time**, on this machine with the v8 rows on disk: address
  export about as before; house numbers and postcodes about 6 minutes
  (430.8 million addresses at the trial's 1.25 million a second); the
  join about 3 minutes; the index about 45 minutes (v8: 2,504 seconds;
  +2% records, +5.5% postings); names and pointers under a minute.
  About an hour, one thread but for the export. Nothing is stamped again,
  which was the long step of v8.
- **Memory while building**: not known for the planet. The trial took 4.4
  GB for 9.9 million records, part of it the mapped input. The v8 planet
  build's peak was not recorded. The full build will not fit the 6 GB of
  this trial.
- **Disk while building**: sorted addresses about 43 GB (3.65 GB for the
  trial's 36.9 million), the joined rows 28.5 GB beside the v8 rows that
  are already there, house numbers 13.4 GB, the index 84.5 GB: about 170
  GB at the most, about 115 GB if the sorted addresses are removed once
  the house numbers are written. `/mnt/scratch` has 176 GB free now.

## What is not shown by this

- Typeahead was not compared (the seven sets run with it off). The one
  stored form changes what a finished word completes to ("fifth" asks for
  "5"), so the fair typeahead sets must be run before v9 serves.
- The area has no Spanish, French, Italian or Portuguese streets, so the
  street-type forms of those languages were built and unit-tested but not
  run against cases.
- Live reads: a file past 4 GiB must be read by the deployed Worker
  before any switch (the lesson of v8). The trial files are all under it.
- A postcode followed by a house number and nothing else ("1015CJ 109"),
  a complete address in the Netherlands, is not read as one yet.

## Second round (2026-12-22, later)

What changed in v9 after the first comparison, and the measurements behind each.

**Compact tables on the live prototype (v8).** `cells.steps` and `records.steps`
were uploaded beside the v8 index and the prototype Worker deployed once. Memory
header on fresh isolates: 38 MB (was 81). With 20 forced reloads at once, five
times: 100 of 100 answered, 48 to 88 MB (was 81 to 180). 160 sampled cases
against the local server: same answers, same reads (6,680 each).

**Numbered set scored by address.** `scripts/proto_score_numbered.py` scores a
result as right when the house number (folded to letters and digits), the street
words and the point agree, and prints the old by-name score beside it.

| | by name | by address |
|---|---|---|
| planet v8, 293 cases | 292 | 292 |
| trial area v8, 60 cases | 59 | 59 |
| trial area v9, 60 cases | 30 | 59 |

The 29 that differ in v9 are the same address shown as it is written
("171-40 105 AVE" for the expected "17140 105 AVE").

**Typed queries, v8 against v9.** The fair typeahead sets have 19 cases in the
trial area: 10 first, 12 in five, for both. Because that is thin, the seven
sets' in-area cases (520) were also run as typed, cut two characters short and
cut at 60%:

| | v8 first | v9 first |
|---|---|---|
| two characters short | 392 | 393 |
| cut at 60% | 302 | 302 |
| whole (typeahead on) | 475 | 477 |

Three cases are lost and five gained. Two of the lost are an abbreviation now
read as the long form ("Str." as "Straße"), which shows an order v8 already has
for the long form: with the town half typed, the street outranks the numbered
address. One ("1462 State Route 10") is one form matching more streets than the
candidate list holds. Three fixes came out of this run: a written-as-typed
tie-break (`WRITTEN_FORM_BONUS`, so "Belvédèrestraat" is not answered with
"Belvederestraße"), eight record reads kept for the last pass
(`LAST_PASS_RECORD_BUDGET`; on planet v8 three cases of 3,500 go from no answer
to an answer, nothing else changes), and bare-postcode readings kept to the
strict pass.

**Postcodes are their own terms.** A postcode is indexed as `\u{4}<code>`, not
as a word: it is out of the typo file and out of the words that complete what
is typed. In the trial area the typo file is 613 MB without them and 746 MB
with (v8: 571 MB). With postcodes in it, a mistyped postcode after an address
changed none of nine answers, and a mistyped postcode alone was answered with
three neighbouring postcodes; without, it is answered with nothing. Cost of
leaving them out: a half-typed postcode ("1015 C") completes nothing.

**Postcode and number.** "1015CJ 109", "1015 CJ 109", "6227TP 43" and
"10118 350" answer the address (strict pass, 13 to 32 reads); "1015CJ" and
"1015 CJ" the postcode; with a town after it, the town must match.

**Stamped rows are matched to a metre.** `proto-join` looked the stamped row up
by the exact text of the street's middle point, whose seventh decimal differs
between runs of the export. In the Romance area that left out 17,826 of 642,172
address streets; matched to 1e-5 degrees with the neighbouring cells it leaves
out 1,435.

**Romance-language area** (Catalonia with southern France, Lisbon, São Paulo:
3.5M records, 14.1M addresses, index 1.9 GB). 60 sampled addresses per group,
right = that address first. v8 is the planet index, v9 the area index.

| group, as typed | v8 | v9 |
|---|---|---|
| Brazil, as the data writes it | 58 | 57 |
| Brazil, type short ("R.", "Av.") | 58 | 57 |
| Spain, as the data writes it | 58 | 58 |
| Spain, "Carrer" for the data's "CALLE" | 2 | 56 |
| Spain, type short ("C/", "Av.") (53) | 50 | 50 |
| France, as the data writes it | 60 | 60 |
| France, type short | 34 | 34 |
| Portugal, as the data writes it ("R", "AV") | 57 | 57 |
| Portugal, type spelled out ("Rua") | 0 | 57 |
| Portugal with a saint, as the data writes it ("R S JOSE") | 60 | 59 |
| Portugal with a saint, type spelled out | 0 | 58 |
| Portugal with a saint, type and saint spelled out | 0 | 60 |

What was added for it: "carrer", "avinguda", "passeig", "plaça" in the one
form; Portugal's address rows get their street type spelled out in the name
("Rua S JOSE"), and both "São" and "Santa" as names they are found under where
the row has a lone "S". France's 26 misses are all "r." for "rue" after a house
number, in both indexes; not fixed.

**San / Santa / São joined: measured, not done.** Joined (trial switch
`PROTO_SAINTS=1`), nothing was lost on the address groups and the saint group
went from 9 to 59 of 60. But the 120 most prominent towns with a saint word,
typed to two letters past it ("São Ro", "Sant Cu"), fell from 46 first and 82
in five to 26 and 39. The hidden names for Portugal reach 60 of 60 without the
join. The switch stays in the code, off.
