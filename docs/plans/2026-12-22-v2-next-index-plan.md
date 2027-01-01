# What the next index should store (plan, not built) (2026-12-22)

> Items 7, 1, 2, 3 and 5 are now built on a trial area and compared with
> v8: see `2026-12-22-v2-index-v9-trial.md`, which also says where the
> build departs from this plan and corrects its size estimate. Item 6 was
> counted and is not built; item 4 waits.

The numbered-street work and the written-address set
(`2026-12-22-v2-numbered-streets.md`, `2026-12-22-v2-written-addresses.md`)
were both done on the query side, against index v8 as it is. This lists
what the query side cannot do, or does at a cost, and what storing it would
take. Nothing here is built.

## What the measurements say is missing

Counted on the Overture address data the index is built from (2026-07-22,
430.8 million addresses with a street and a number):

| | count |
|---|---|
| addresses with a postcode | 333.5 million (77%) |
| distinct postcodes | 2.62 million |
| streets (one name in one town) | about 12.3 million |
| street and postcode pairs | about 19.8 million |
| addresses with a unit | 49.8 million (12%) |

No postcode at all in the source: Italy, Japan, Taiwan, Colombia, Chile,
Serbia, New Zealand, Estonia, Hong Kong; Germany 21%. No addresses at all:
the UK.

## The list, by what it fixes

### 1. Postcodes (the largest gap left)

Fixes: "Breitscheidstraße 111a, 01237", 20 of the 29 cases still failing in
the written-address set, and every "street, postcode" query in the 77% of
addresses that have one. Today the postcode is dropped by the build.

Store:

- the postcode as a search word on the address street's record, one
  posting per street and postcode pair;
- a place entry per postcode (centre and extent of its addresses), so a
  postcode alone resolves as the place, like a town name does;
- in the house-number block, the postcode once per run of numbers that
  share it, so a result can show it and a number that exists under two
  postcodes of one street can be told apart.

Size: 19.8 million postings at 28 bytes, 0.56 GB; 2.62 million place rows
at about 48 bytes, 0.13 GB; block headers under 0.2 GB. Together under
1 GB.

Open point: Dutch, Canadian, Brazilian, Portuguese and Singapore postcodes
are nearly one per building (NL 462 thousand, CA 779 thousand, BR 1.13
million). They are worth the place rows (a Dutch postcode and a number is a
complete address) but make up most of the 2.62 million.

### 2. One stored form for words that are written several ways

Fixes without extra readings at query time: 5 / 5th / Fifth (today up to
four extra readings per numbered-street query, p50 34 reads against 21 for
other addresses); Str. / Straße / straat, Av. / Avenida, C/ / Calle, R. /
Rua, Rue, Via, P.zza, V.le (today up to five extra readings, and only for
the short forms listed in `written.rs`); Sankt / Sint / San / Santa / São /
Saint with St., S., Sta.; ä / ae, ö / oe, ü / ue. The last two groups are
not done on the query side at all, because "st" and "ue" are in most
English queries and every one of them would pay.

Store: the record keeps its words as they are (typeahead and typo
correction need them) and gets one more word per foldable word, the
canonical form: `5` for 5th / Fifth / 05TH, the short street type for each
language's long one, `st` for every saint word, the plain-vowel form for
ae / oe / ue. The query is folded the same way, once, with no variants.

Size: one posting per folded word. Street records with a type word in
French, Spanish, Portuguese, Italian, German or Dutch, and numbered
streets: on the order of 30 to 40 million postings, about 1 GB.

Risk: a canonical form joins words that are not the same ("St" street and
"St" saint already are; "5" the house number and "5" the street). Scoring
must still prefer the form as typed; the 0.05 mark-down for a respelled
reading does this today and stays.

### 3. House numbers as written

Fixes: the Japanese result shown as "里中町三丁目 65" for 6-5; "12 bis"
shown as "12BIS".

Store: beside the compared form (letters and digits only), the number as
the source writes it, where the two differ. About 20 million Japanese
numbers and the bis / ter / letter ones: about 0.15 GB.

### 4. Units

Today an address with units is found as the building, and the unit asked
for is ignored unless written "12b" for number 12, unit b. 49.8 million
addresses have one (Australia 30%, Canada 36%, Portugal 52%, Taiwan 61%).

Store: nothing new (the unit is already in the house-number row). What is
missing is the query side: recognising "Unit 9", "9/105", "Apt 3", "3º B"
and returning that row. Listed here so it is not lost; it needs a set
first, and the written-address set has only 10 unit cases probably because
unit addresses mostly fail the "found as stored" check (Australia: 37 of
600 passed); that was not looked into.

### 5. The street behind a missing house number

Today a street known only from its addresses is returned with `id: null`.
The road of the same name usually exists in the index with a GERS id, but
is not linked to the address street.

Store: on the address street's record, the id of the nearest road record
with the same folded name, found when the index is built. 17.4 million
address streets at 16 bytes: 0.28 GB. Then a missing house number returns
a real street id.

### 6. How well known a place is (from the typeahead order work)

Measured in `2026-12-22-v2-typeahead-order.md`: a division carries its
population and class, and with those the order of half-typed towns and
countries could be put right on the query side. A place carries only a
weight for its category: every monument has the same 255. So a landmark
half typed loses to a small town with a shorter name ("eiffel" gives
Eiffelton), and the one meant cannot be told from the places named after
it. 6 to 8 of 80 landmarks are first while typing; 55 of the 74 that are
not have a record under the name typed and are ranked low.

Store, in the byte that now holds the category weight (no growth):

- for a place, building or natural feature that can be tied to a
  Wikidata item, a measure from the number of Wikipedia languages that
  have an article on it (the measure the fair sets were drawn by, so the
  final figure needs a set drawn by something else: visitor counts, or
  a hand-made list);
- for the others, the category weight as today, scaled so that the best
  of them stays below a well-known one.

Where the tie comes from: divisions and the base theme carry a Wikidata
id; places do not. A place or building gets the id of a base-theme
feature or division of the same folded name within a short distance, and
of nothing else. How many landmarks that reaches is not known; count it
on the two fair sets' 140 landmarks before building.

Also from that work, both for the build and at no cost in bytes:

- categories that now weigh nothing (mountain, lake, statue among them)
  get a weight;
- a record gets the names of the same thing in the other themes (a
  building and a place for one landmark each hold some of its names;
  the typed name is often on the one that ranks low).

### 7. Smaller tables in memory (from the 503s)

Measured in `2026-12-22-v2-fresh-start-503.md`: the tables a Worker
holds are 52 MB on disk and 81 MB in memory, of a limit of 128 MB. Two
loads at once went over it and the platform ended the isolate. That is
fixed on the Worker's side, but the margin is thin. The target is under
about 40 MB in memory: the record offsets (19 MB) and the cell index
(11 MB) sampled, as the dictionary's index already is, at the cost of a
slightly longer read; the area filter (10 MB) left as it is. No growth
in R2; needs an index build because the files change.

### 7. Not for the index

- The UK has no addresses in Overture. Nothing to store; it is a data
  question (a street with its town is what can be returned).
- A place name of six words ("San Nicolás de los Garza, México") is past
  the five-word limit of the query reader; a query-side limit.

## Cost

| | now (v8) | next index |
|---|---|---|
| index in R2 | 79.8 GB | about 82 to 83 GB (+2.5 to 3 GB) |
| R2 storage a month ($0.015 a GB) | $1.20 | about $1.24 |
| lookup object | 8.9 GB | about 9.1 GB (2.6 million postcode words and the canonical forms) |
| build on this machine | 42 minutes for the main files; the house-number, pointer and name files on top (not timed together) | a few minutes more (one more pass to link roads, item 5) |
| upload | 80 GB, about 8 minutes, free | the same |
| load of the lookup object | about 10 minutes, free inside the month's allowance, $0.70 at list price | the same; under the $5 limit |
| while two indexes are kept side by side | about $3 a month more | the same again for each one kept: with v7, v8 and a new one all kept it is about $6 a month over one index |

So the size and the build are not the cost. The cost is the work and the
proof:

| step | what | size of the work |
|---|---|---|
| 1 | Postcodes through the export, the build and the place directory; "street, postcode" and "postcode" queries | the largest: three files change format |
| 2 | Canonical forms in the tokenizer, on both sides, per language; the query-side variants for the same words removed | medium; the tokenizer is shared, so the old sets catch a mistake at once |
| 3 | Numbers as written, in the house-number row | small |
| 4 | Road link for address streets | small to medium (a spatial join at build time) |
| 5 | Units | query side only; needs a set first |

Each step is one index build (42 minutes for the main files and the
smaller files after, locally, under the compute lock) and one run of all seven sets before and after. Steps 1 to 4 can
share one build if each has its switch, as v8 did.

## How it would be judged

The sets as they stand, with the same rule (no set loses, held-out parts
not read):

- written addresses: postcode with no town, 10 of 30 right today; the
  target is the rate of "postcode and town", 30 of 30.
- numbered streets and written addresses: the same results with the
  query-side variants switched off (`ordinals=0`, `written=0`), and fewer
  reads: numbered streets p50 34 today against 21 for plain addresses.
- missing house number: 89 of 100 by the set's score; with the road link
  the answers get ids, and the five that are right but spelled as the
  road become right by the first score as well.
- the 32-bit check: any file past 4 GiB is read live before the switch
  (postings and records already are; the lesson of v8).

## What is not known

- Whether a postcode's place entry should be a point with a radius or the
  hull of its addresses. A long rural postcode is badly served by a
  radius; the hull costs more bytes. Measure on the 2.62 million before
  choosing.
- How many roads carry the same folded name as an address street within
  reach (item 5). The Miami case shows it can fail: the road was stamped
  Kendall and the addresses Miami.
- Whether folding ae / oe / ue joins words that should stay apart outside
  German (Danish, Dutch, Finnish names). Count collisions per country
  first.
