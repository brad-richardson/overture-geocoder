# Addresses on numbered streets: 5, 5th and Fifth (2026-12-22)

Status: **fixed on the query side, no new index; live on the prototype.**
Switch: `ordinals=0` on a request turns all of it off.

Reported by the coordinating session: "350 Fifth Avenue, New York" found
nothing and took 6.1 s; "200 Second Avenue, New York" gave Kingston; "100 1st
Street, San Francisco" gave Richmond; "1600 Pennsylvania Avenue, Washington
DC" listed the street before the address.

## 1. The count

US address streets in the index (2026-12-16 release): 5,299,815, holding
about 115 million addresses. Of these, on streets named by a number:

| How the source writes it | Address streets | Addresses | Share |
|---|---|---|---|
| With the ending: `5th Ave`, `West 42nd Street` | 293,899 | 10,696,454 | 91.5% |
| Bare: `5 AVE`, `W 42 ST` | 14,126 | 599,792 | 5.1% |
| Spelled out: `FIFTH Avenue` | 17,720 | 392,938 | 3.4% |
| Together | 325,745 | 11,689,184 | about 10% of US addresses |

By city (addresses on numbered streets; the 13,793 cities that have any):

| City | `5th` | `5` | `Fifth` |
|---|---|---|---|
| Miami | 442,732 | | |
| **New York** | | **435,223** | |
| Phoenix | 238,367 | | |
| Tulsa | 140,235 | | |
| Los Angeles | 135,878 | | |
| Seattle | 134,253 | | |
| Washington DC | 114,643 | | |
| Portland | 97,706 | | |
| Chicago | 78,376 | 2 | |
| San Francisco | 71,072 (1st to 9th written `01ST ST` … `09TH ST`) | | 1 |
| Saint Cloud MN | 5 | 11,450 | |
| Toledo OH | | 4,063 | |
| South Boston MA | | | 8,967 |
| Fresno | 247 | | 6,824 |
| Winston-Salem | | | 4,877 |

- A city is nearly always in one form throughout. New York is the whole of
  the large bare case: every one of its 435,223 such addresses is `5 AVE`
  style, and none has the ending. 571 cities are mainly bare, 2,645 mainly
  spelled out (small ones), the rest with the ending.
- Before the fix a query met the source only when written the source's way.
  People write "5th" or "Fifth"; so all of New York's numbered streets, all
  of San Francisco's first nine, and every spelled-out city were unreachable
  one way or the other.
- 83,525 more address streets carry a number after the street word
  (`Avenue 5`, `Road 12`, `Highway 90`). Those are not ordinals and are left
  alone.

## 2. The fix

All in the query; the index is untouched.

- **The forms meet.** A reading of the query as a street is also tried with
  its numbered word written the other ways: `5th`, `5`, `fifth`, `05th`, and
  `forty second` / `42nd` / `42` up to 250. A spelled-out or bare number
  counts only before a street word (st, ave, rd …) or in a reading that has a
  house number, so "Second Cup" and "Route 9" are not rewritten.
- **A gap in the compass rewrite, found on the way.** "East 8th Street" has
  to become `E 8 ST`, and the tokenizer joins single letters and digits
  standing side by side (`e8 st`). The existing east/E rewrite did not join
  them, so "25 East 8 Street New York" already failed before today, at 1,600
  reads. Both rewrites now join as the tokenizer does.
- **The address before its street.** In a reading with a house number, the
  address streets are read first and the streets standing in after them; and
  in the list, no stand-in street comes before an address whose number,
  street and place all match. "1600 Pennsylvania Avenue" is on "Pennsylvania
  Avenue Northwest", so the street called exactly "Pennsylvania Avenue" used
  to win on its name.
- **Of two streets in one town, the one as typed.** Halton Hills has a "27
  Side Road" and a "27th Side Road"; a street found under another spelling
  than the one typed is marked down a little (0.05), so the typed one stays
  first.
- **House-number blocks per query: 8, was 3** (four spellings now share
  them). Once they are used up no further address record is read: it could
  not be confirmed anyway, and reading them was seven more rounds. That
  second step brought "350 Fifth Avenue, New York" from 5.7 s to 1.7 s live
  with the same answer.

The reported queries, live, nothing cached, time inside the Worker:

| Query | Before | After | Time after |
|---|---|---|---|
| 350 Fifth Avenue, New York | nothing (6.1 s) | 350 5 AVE, New York | 1.7 s |
| 350 5th Avenue, New York | nothing (7.4 s) | 350 5 AVE, New York | 1.4 s |
| 200 Second Avenue, New York | Kingston | 200 2 AVE, New York | 2.1 s |
| 100 1st Street, San Francisco | Richmond | 100 01ST ST, San Francisco | 1.0 s |
| 350 Fifth Avenue, Manhattan | River Edge NJ | 350 5 AVE, New York | 1.1 s |
| 1600 Pennsylvania Avenue, Washington DC | the street | 1600 PENNSYLVANIA Avenue Northwest | 0.8 s |
| 1600 Pennsylvania Avenue Washington | Anacortes WA | 1600 PENNSYLVANIA Avenue Northwest, DC | 1.8 s |

Not solved:

- **Still 1 to 2 s.** These queries try four spellings in a state-sized area
  ("New York" is also the state), about 50 to 80 reads. Faster needs the
  forms folded into one at index time (below).
- **"350 Fifth Avenue, Manhattan"** now lists New York first, but the River
  Edge NJ address has the same score (it lies inside the box around
  Manhattan); the order between the two is a tie.
- **"3103 Twentieth Street SE, Washington"** (one case of the new set):
  Washington state has many "20th Street SE", and the eight blocks are used
  up before the DC one. With "Washington DC" it is found.
- **Typed bare with a compass letter** ("25 E 8 St" in a city that stores
  "East 8th Street"): the query's `e8` is not taken apart again. People
  rarely write it so; not built.

**For the next index version** (no build now): index a numbered street under
one canonical form of its number as well, so a query needs one spelling
instead of four. That would take these queries to the cost of an ordinary
address (about 20 reads) and removes the need for the rewrites.

## 3. The new set

`benchmarks/numbered-street-address-cases-v1.json`, written by
`scripts/proto_make_numbered_street_cases.py`: 293 addresses on numbered
streets in 16 cities (New York 60, San Francisco 30, Miami 25, Phoenix,
Seattle, Washington DC and Calgary 20 each, Chicago, Los Angeles and Portland
15 each, Tulsa, Saint Cloud, Fresno and Winston-Salem 10 each, Toledo 8,
South Boston 5). Each is written the way people write it, whatever the source
stores: the street type in full, the number as "5th" (207 cases) or "Fifth"
(86), the compass word in full, the city with or without its state. Scored
like the address set (name and within 200 m). Held-out part by the usual
rule: 77 cases; 216 looked at.

| Set, rank 1 | Before | After (local) | Looked-at | Held-out |
|---|---|---|---|---|
| **Numbered streets (293)** | **124** | **292** | 97 → 215 of 216 | 27 → 77 of 77 |
| Addresses (900) | 879 | 883 | +3, −0 | +1, −0 |
| Feature in place (1250) | 1188 | 1188 | 0 | 0 |
| Divisions (900) | 867 | 867 | 0 | 0 |
| Places (2000) | 1787 | 1787 | 0 | 0 |

No set loses, looked-at or held-out. The four gained in the old address set
come from reading address streets before stand-in streets ("5665 Highway 90
Mobile AL 36582", "Moosgasse 9 Limpach", "AMERICO VESPUCIO 1856 SAN RAMÓN").

On the way two versions did lose and were not kept: favouring address
candidates across all readings lost four feature-in-place cases ("3rd Street
Carthage MO" pushed out by addresses), and without the 0.05 for the typed
spelling two more.

Reads per query (local, limit 10):

| Set | p50 before | p95 before | p50 after | p95 after |
|---|---|---|---|---|
| Numbered streets | 31 | 897 | 32 | 58 |
| Addresses | 21 | 33 | 21 | 36 |
| Feature in place | 16 | 58 | 16 | 63 |

## 4. A query that finds nothing

Measured on 150 queries made to find nothing (made-up words, made-up names
with and without a real town, made-up streets in a real town, real streets
with a number that is not there) and on the 5,343 set cases, with the reads
at each pass boundary now reported in `metadata.pass_reads`.

What the passes cost (reads, local, all 5,493 queries):

| Pass | Answered right | Its cost then (p50 / p95 / max) | Found nothing | Its cost then (p50 / p95 / max) |
|---|---|---|---|---|
| Exact | 4,709 | 6 / 23 / 80 | 504 | 1 / 14 / 39 |
| One word misspelled | 253 | 94 / 251 / 592 | 224 | 78 / 327 / 645 |
| Typo lists | 17 | 38 / 199 / 199 | 183 | 65 / 310 / 418 |
| Place ignored | 38 | 1 / 9 / 14 | 120 | 0 / 0 / 56 |

So the time goes in the two typo passes, and **a typo pass that will find
the answer costs the same as one that will not** (94 against 78 reads at the
median). A limit on reads therefore cannot tell them apart:

| Limit per pass (reads) | Right answers lost (of 5,017) | Find-nothing queries, reads p50 / p95 / max |
|---|---|---|
| none (today) | 0 | 60 / 299 / 902 |
| 300 | 5 | 60 / 299 / 660 |
| 200 | 24 | 60 / 278 / 460 |
| 150 | 55 | 60 / 238 / 373 |
| 100 | 119 | 60 / 188 / 273 |

A limit on the total, checked between passes, is worse (27 lost at 300).

The same in time, from the live run of the four old sets (first time, as a
client sees it): right answers p50 595 ms, p95 1.9 s, p99 3.0 s, slowest
6.4 s; find-nothing queries p50 0.96 s, p95 4.0 s, slowest 7.1 s.

| Deadline | Right answers lost (of 4,721) | Set misses cut short (of 329) | Find-nothing cut short (of 150) |
|---|---|---|---|
| 2.5 s | 86 (1.8%) | 34 | 30 |
| 3 s | 47 (1.0%) | 25 | 18 |
| 4 s | 18 (0.4%) | 16 | 7 |
| 5 s | 5 (0.1%) | 10 | 3 |

**Suggestion.** A deadline of 4 s inside the Worker, after which no further
pass is started and what has been found is returned, with
`metadata.gave_up: true`. It caps the worst case at about 4 s plus the pass
in flight (today 9 s), and costs 18 right answers in 4,721, all of them
answers that took over 4 s, beyond the 3 s named as acceptable. It is not
built: it loses set cases, so by the rule it is Brad's decision. A read
limit (`give_up=<reads>`, off) is built for trying one out.

What would help more than a limit: the two things that made today's misses
slow were not the giving up but wasted reads inside a pass, and both are
fixed without losing a case: the wrong spelling of a numbered street (p95 of
that set 897 → 58 reads) and address records read after the number blocks
were used up. The typo passes are the remaining cost, for hits and misses
alike; making them cheaper (the typo file already holds name signatures in
v8) is the next place to look.

## 5. The live run

All five sets against the deployed prototype (Worker version 18cf0b1b, v8
index, `autocomplete=false`), 5,343 requests, none failed or retried.
Every case has the same rank live as locally.

| set | cases | rank 1 live | local | live before (v8) | lost | gained | looked-at | held-out |
|---|---|---|---|---|---|---|---|---|
| numbered streets (new) | 293 | 292 | 292 | (124 local, switch off) | 0 | 168 | 215 / 216 | 77 / 77 |
| addresses | 900 | 883 | 883 | 879 | 0 | 4 | 640 / 651 | 243 / 249 |
| feature in place | 1,250 | 1,188 | 1,188 | 1,188 | 0 | 0 | 843 / 886 | 345 / 364 |
| divisions | 900 | 867 | 867 | 867 | 0 | 0 | 605 / 629 | 262 / 271 |
| places | 2,000 | 1,787 | 1,787 | 1,787 | 0 | 0 | 1,231 / 1,374 | 556 / 626 |

Time as the client saw it (ms, p50 / p95), live before → after: addresses
653 / 1,123 → 632 / 1,103; feature in place 542 / 1,790 → 635 / 2,054;
divisions 337 / 1,216 → 363 / 1,440; places 756 / 2,301 → 817 / 2,499.
The reads per query barely moved (section 3), and the two runs were hours
apart, so the 5 to 15% on the last three is not shown to come from the
change; it is not shown to be noise either. The numbered set: 539 / 1,395.

The 150 find-nothing queries, time inside the Worker, before → after:
p50 898 → 847 ms, p95 3,891 → 3,577 ms, max 6,961 → 8,295 ms; over 3 s
16 → 13, over 4 s 6 → 6. The change did not make giving up faster; the
deadline in section 4 is what would.

One answer changed: "98765 SW 102ND ST MIAMI FL" (a number that does not
exist) gave five streets named Southwest 102nd Street outside Miami, with
the place ignored; it now gives nothing, after 881 reads and 8.3 s. With
the stand-in streets read after the addresses, they no longer reach the
finalists in the last pass. Neither answer is the Miami street, which is
what it should give.
