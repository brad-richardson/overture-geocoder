# Index v9 for the whole world — 2026-12-23

PROTOTYPE. The v9 index (`2026-12-22-v2-index-v9-trial.md`) built for the
whole world on one machine, tested against planet v8 with the same query
code, **not uploaded**. Same inputs as v8: rows of 2026-12-16.0 (streets
2026-11-18.0), addresses of 2026-07-22.0.

## Build

| stage | time | peak memory |
|---|---|---|
| export addresses (8 threads, 20 GB limit) | 1,912 s | 23.8 GB |
| numbers | 446 s | 1.3 GB |
| join | 297 s (219 s second pass) | 4.0 GB |
| build | 2,564 s (2,459 s second pass) | 39.0 GiB, 39.6 GiB second pass, under a 40 GiB cap |
| names, pointers | 63 s | maps the records file |

First pass 00:25 to 01:53 UTC. A second pass of join and build (02:14 to
03:01) followed two findings below. Least free disk on the fast disk 90 GB;
the read-once files (40 GB of sorted addresses, 66 GB of DuckDB spill, 28
GB of rows) were on the large disk.

| | v8 | v9 |
|---|---|---|
| records | 151.7 M | 154.3 M |
| postings | | 1,105 M |
| size | 79.83 GB | **82.97 GB** |
| tables in the Worker's memory | 34.9 MB | 35.8 MB |

Largest files: postings 31.1 GB, records 28.2 GB, numbers 13.7 GB, typo
file 5.0 GB, inline dictionary 3.4 GB. 430.8 M addresses in 17.4 M address
streets, 2.63 M postcodes. At R2's $0.015 per GB-month v9 is $1.24 a month;
with v8 kept, $2.44.

## What the world showed that the trial area did not

1. **Compass word with a numbered street.** "1802 North 7th Street, Fresno"
   found only the road: in one form "7th" is already "7" when the compass
   word is swapped, and "n 7" was then joined to "n7" as "N 7 ST" is
   stored, while "N 7TH ST" is stored apart. Both are tried now. Query
   side; 8 cases of the numbered set.
2. **Letter case in the stamp match.** One address export writes "East 93Rd
   Street", the next "East 93rd Street"; the join matched names exactly
   and left 5,183 address streets out. Lowercased: 1,069 left out. Needed
   the second pass.
3. **A last word still being typed.** "shah al": "al" is "alameda" in its
   one form, which "Shah Alam" does not begin with. An unfinished last
   word is also tried as written.
4. **Written-form bonus while typing.** "dushan" put the county Dushan
   before Dushanbe. Mid-word the bonus now counts for streets and addresses
   only, whose words are what the one form joins.

## Tests, planet v8 against world v9, same query code

First place, all cases (held-out ones included in counts, never read):

| set | n | v8 | v9 |
|---|---|---|---|
| written addresses | 397 | 368 | 376 |
| missing house number | 100 | 89 | 94 |
| numbered streets, by name as v8 showed it | 293 | 292 | 260 |
| numbered streets, by address | 293 | 292 | 290 |
| addresses | 900 | 883 | 871 |
| feature in place | 1,250 | 1,188 | 1,187 |
| divisions | 900 | 871 | 871 |
| places | 2,000 | 1,787 | 1,787 |
| fair typeahead v1, first / in five | 298 | 155 / 212 | 155 / 212 |
| fair typeahead v2, first / in five | 199 | 92 / 125 | 91 / 125 |

What stands behind the sets where v9 is lower:

- Numbered by address, 2: "1743 1/4 West 64Th Street" and "2643 2645 N
  SECOND ST", the same addresses at 0 m, shown as the source writes them.
- Addresses, 12 by the set's own score: 11 are the same record with
  Portugal's street type spelled out ("Rua VASCO DA GAMA 137" for "R VASCO
  DA GAMA 137"); with those and same-named addresses nearby counted, v9 has
  13 wrong answers and v8 14.
- Written addresses: 21 gained; 7 no longer the expected record but
  another address written the same 2 m to 240 m away (five in Japan). Both
  indexes hold one answer for such a pair; which one changed.
- Feature in place, 1: "27th Side Rd Halton Hills ON" answers "27 Side Road",
  a part of the same road 1.1 km on, before "27th Side Road". Not fixed.
- Fair typeahead v2, 1: "santa cr" answers a place named "STA" in Costa
  Rica before Santa Cruz de la Sierra ("Sta" is "Santa" in v9, "cr" reads
  as the country). Second place; not fixed.

Romance cases (60 a group, v8 → v9): BR as data 58 → 57, BR short 58 → 57,
ES as data 58 → 58, ES Catalan type 2 → 56, ES short 50 → 50 of 53, FR as
data 60 → 60, FR short 34 → 34, PT as data 57 → 57, PT type spelled out
0 → 57, PT saint as data 60 → 59, type spelled out 0 → 58, type and saint
spelled out 0 → 60. Saint towns unchanged in all six rows.

The trial area with the final query code: 520 cases typed two characters
short 392 → 393, cut at 60% 302 → 301, whole 475 → 477.

Not checked: the index in the deployed Worker (files past 4 GiB only fail
there); memory and speed live; anything on the 2026-12-16 addresses.
