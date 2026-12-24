# v2 forward: what a query that finds little reads

2026-12-24. PROTOTYPE, branch `v2/local-iteration`. A table, no change.
Local server on world index v10, joined reading off, `limit=5`. The numbers
come from the answer's own `metadata` (`storage`, `pass_reads`, `rounds`).

A query runs up to four passes and stops at the first that finds something:
as written (strict); one word may be misspelled, driven from the other words
(one typo); one word may be misspelled, driven from the terms one edit away
(fuzzy); the town does not have to match (ignore town). Before them the
areas named in the query are resolved.

## Reads per query

| Queries | n | answered | median | 95th pct | over 100 reads | rounds, median |
|---|---|---|---|---|---|---|
| Places set v2 (first 400) | 400 | 400 | 14 | 29 | 0 | 3 |
| Written addresses | 397 | 395 | 22 | 45 | 7 | 5 |
| Nonsense words | 20 | 0 | 25 | 35 | 0 | 3 |
| Nonsense words and a real town | 20 | 0 | 17.5 | 44 | 0 | 2.5 |
| Split/joined street set | 180 | 123 | 127 | 377 | 101 | 8 |
| Split street name, town without addresses | 20 | 20 | 260.5 | 412 | 20 | 9 |

So the cost is not that of a query that finds *nothing* (nonsense stops at
about 25 reads: no word is in the dictionary, there is nothing to drive
from). It is that of a query whose words all exist, but not together: a
real street word, a real town, and no record with both. Among ordinary
queries it is rare (7 of 397 written addresses, 0 of 400 places).

## Where the reads go (mean per query)

By pass:

| Queries | areas | strict | one typo | fuzzy | ignore town |
|---|---|---|---|---|---|
| Places set v2 | 8.1 | 7.6 | 0 | 0 | 0 |
| Written addresses | 13.1 | 10.0 | 1.9 | 2.3 | 0.3 |
| The 7 written addresses over 100 | 9.4 | 7.9 | 103.9 | 122.4 | 19.3 |
| The 101 of the split/joined set over 100 | 5.5 | 8.9 | 63.8 | 159.0 | 16.0 |
| Split street name, town without addresses | 5.5 | 7.4 | 63.0 | 157.9 | 22.1 |

By file:

| Queries | dictionary | typo table | posting chunks | whole lists | records | other |
|---|---|---|---|---|---|---|
| Places set v2 | 7.0 | 0 | 0.1 | 1.0 | 4.6 | 2.9 |
| Written addresses | 11.6 | 2.0 | 0.5 | 1.7 | 3.2 | 5.9 |
| The 7 written addresses over 100 | 68.9 | 107.0 | 7.3 | 15.0 | 53.3 | 4.3 |
| The 101 of the split/joined set over 100 | 99.8 | 53.8 | 13.8 | 18.5 | 63.4 | 3.9 |
| Split street name, town without addresses | 98.2 | 42.7 | 17.1 | 16.6 | 76.6 | 4.8 |

## What this says

- **The fuzzy pass is about 60 % of a heavy query, the one-typo pass about
  25 %.** The strict pass and the areas together are about 13 reads, as for
  any query.
- **The dictionary is the largest single reader (about 100 of 260)**, at
  about 12 KB a read. In the fuzzy pass every term one edit away from a
  word is looked up in the dictionary to find its list. These are many
  small reads of one file.
- **Records are second (about 60 to 77)**: candidates read to be checked
  against a query they cannot match.
- The reads are already made together: 260 reads in about 9 rounds. Live,
  time follows the rounds and the slowest read of each round, so the price
  is less than 260 single reads, but each round with 30 reads waits for
  its slowest.

## Whether half can be avoided or bundled (not measured yet, no change)

Three candidates, in the order I would measure them:

1. **Bundle the dictionary reads of a pass.** If the terms one edit away
   lie in neighbouring dictionary blocks (they share a prefix when the edit
   is late in the word), many of the 100 reads are next to each other or
   the same block. Needs a list of the offsets read per query to count
   repeated and adjacent blocks. This alone could be the half.
2. **Stop the wider passes earlier.** A switch exists (`give_up=`, reads
   after which no further pass starts; off). The split/joined control and
   the typo sets would show what a limit of, say, 100 loses. A limit trades
   answers for reads and has to be measured on every set.
3. **Check candidates on the posting entry before the record.** The record
   reads of the typo passes are for candidates that fail; if the entry
   already shows the town cannot match, the record need not be read.

Next step, when asked: the offsets per query for point 1 (a measurement
only), then a proposal with marks before any change.
