# v2 forward: what a query that finds little reads

2026-12-24. PROTOTYPE, branch `v2/local-iteration`. A table, no change.
Local server on world index v10, joined reading off, `limit=5`. The numbers
come from the answer's own `metadata` (`storage`, `pass_reads`, `rounds`).

## Correction, read this first: the live Worker already bundles

The counts below are *logical* reads: what the search asks for. They are
the same locally and live. What a logical read costs live is decided by the
Worker's own layer under the search, and that layer already does both
things this page goes on to consider:

- Reads of one file within 256 KB of each other share one R2 request, up
  to 1 MB a request (`MERGE_GAP`, `MERGED_MAX`; measured 2026-12-22).
- The dictionary and the typo table are files of the lookup object: all
  their reads of one step go there in one call.
- The typo table's row already holds the place and length of each term's
  list, and its dictionary block. The dictionary reads of the fuzzy pass
  *are* the reads of the short lists, which sit in the dictionary beside
  their terms. There is nothing to add to the row.

So the bundling table further down describes a saving that is already
taken live, and the "format change" proposed at the end is void. I wrote
both without checking the Worker's layer; neither is built.

**What a heavy query really costs live** (40 of the 128 heavy queries,
asked once each of the live prototype on index v10, its own counters):

| Per query | median | mean | 95th pct | worst |
|---|---|---|---|---|
| Logical reads | 249 | 236 | 374 | 397 |
| Answered from the data centre's cache | 6.5 | 34 | 160 | 181 |
| Calls to the lookup object | 4 | 4.5 | 8 | 10 |
| Reads those calls answered | 85 | 79 | 189 | 219 |
| Lookup reads that fell back to R2 | 0 | 12.6 | 117 | 215 |
| R2 requests | 73.5 | 71.5 | 142 | 250 |
| Reads that shared a neighbour's request | 11.5 | 20 | 66 | 108 |
| Requests of any kind | 79.5 | 76 | 146 | 253 |
| Rounds | 17 | 23.8 | 77 | 169 |
| Time in the Worker | 4.3 s | 4.4 s | 8.3 s | 11.1 s |

- About 250 logical reads become about 80 requests. The bundling works.
- **The time is felt: 4.3 s at the median, 8.3 s at the 95th percentile.**
  These are rare queries (7 of 397 written addresses, none of 400 places),
  but each one waits seconds for an answer that is usually wrong.
- The time follows the rounds (17 at the median, each waiting for its
  slowest request), not the count of reads. Live there are more rounds
  than locally (10), and a few queries have very many (169).
- So what would help is fewer rounds for a query that is not going to
  find anything: stopping the wider passes earlier (`give_up=`), or
  running the one-typo and the fuzzy pass together. Both can change
  answers and need every set, marks first. Nothing is changed here.

## After the correction: time, the tail, and what was tried (2026-12-24)

**Time follows R2 requests, not rounds.** On the 33 live queries asked
after the lookup object had woken: time = 0.69 s + 55 ms for each R2
request, R² 0.82. Against the rounds the Worker counts R² is 0.25, against
the local rounds 0.60, against logical reads of R2 files 0.51. Requests
and rounds rise together, so these 33 queries cannot say which of the two
is the cause; the fit only says that R2 requests are the better measure.
(I first wrote that time follows the rounds; that was not measured.)

**The tail is the lookup object asleep, not a kind of query.** All lookup
reads that fell back to R2 (up to 215 a query) and all counts of 77 to 169
rounds are in the first seven queries asked. The first two waited about
470 ms for the object, over its 400 ms allowance, and their reads went to
R2; the Worker then leaves the object alone for a while, so the next five
went to R2 too. After that: no fallback, at most 29 rounds.

*Mended on the branch, not deployed* (`geocoder_proto::patience`, used by
the Worker's lookup call): a late answer now only stops the asking for the
rest of that query; the late call is left to finish after the answer has
gone out (`wait_until`), which is what wakes the object; the next query
asks again. The 30 s pause comes after two failures in a row. A broken
object costs a query one wait at most, as before; in each pause period two
queries wait where one did. No timer wakes the object.
Proof so far: unit tests of the rule (a slow first answer, a broken
object, calls in flight together), and the Worker builds for wasm and
answers every route in wrangler's local mode. **Not done: the test in
wrangler's local mode with a simulated slow first answer.** The lookup
object is another script, and a search only reaches it with an index in
the simulated bucket and the object loaded; that set-up does not exist
yet. Until it does, or until a deploy, the Worker's side of this change
is compiled but not exercised.

**The joined reading already takes most split names out of this group.**
With it on (the default since today), the same 128 queries:

| Kind | n | reads, median, joined off | joined on | still over 100 |
|---|---|---|---|---|
| Split street name of the set | 96 | 252 | 24 | 25 |
| Split name, town without addresses | 20 | 260.5 | 263.5 | 20 |
| Joined name of the set | 5 | 110 | 112 | 5 |
| Written address | 7 | 240 | 240 | 7 |

**The two typo passes in the same rounds: not built.** Local rounds of
the heavy queries by pass: areas 1.0, strict 2.4, one typo 3.0, fuzzy 3.2,
ignore town 1.3, together 11.0. Running the one-typo and the fuzzy pass
together can save at most the smaller of the two, 3.0 of 11.0 or 27 %.
The mark was 40 %; it cannot be met, so no code was written. Reads of R2
files by pass: strict 6.9, one typo 34.7, fuzzy 39.7, ignore town 17.1.

**`give_up`, as a table of what each limit costs (nothing switched).** No
wider pass is started once so many reads are spent. All sets, world index
v10, local, joined on; first place unless said:

| Set | no limit | 150 | 100 | 60 |
|---|---|---|---|---|
| Written addresses (397) | 0.947 | 0.947 | 0.947 | 0.947 |
| Missing house number (100) | 0.940 | 0.940 | 0.940 | 0.940 |
| Numbered streets (293) | 0.887 | 0.887 | 0.887 | 0.887 |
| Addresses (900) | 0.968 | 0.967 | 0.967 | 0.967 |
| Feature in place (1250) | 0.950 | 0.922 | 0.922 | 0.922 |
| Divisions (900) | 0.967 | 0.967 | 0.967 | 0.967 |
| Places v2 (2000) | 0.894 | 0.894 | 0.892 | 0.889 |
| Typeahead v1 (298), cases | 154 | 154 | 154 | 154 |
| Typeahead v2 (199), cases | 92 | 92 | 92 | 91 |
| The 128 heavy: answered | 123 | 84 | 74 | 71 |
| The 128 heavy: logical reads, mean | 120 | 109 | 97 | 62 |

My expectation (no set loses more than 1 case at 150) was wrong: the
feature-in-place set loses 35 cases at every limit, even 150. Those
queries spend their reads before the wider pass that answers them. A
limit on reads is therefore the wrong switch: it costs 2.8 points on one
set to save about a tenth of the reads of a rare kind of query.

The baseline column equals the earlier baseline in every set, so the
joined reading as the default changes none of them.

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

## Measured: what bundling would save (no change made)

`read_trace=1` lists every read of a query with its round (a measurement
switch, added for this). 597 queries (the split street names in towns
without addresses, the split/joined set, the written addresses), of which
128 read more than 100 times. Per heavy query, mean: 255 reads, 4.3 MB,
10 rounds; dictionary 97.9, records 64.9, typo table 55.0, whole lists
18.0, posting chunks 14.0, other 4.5.

Reads asked for in the same round of the same file, merged into one when
the gap between them is at most the size given:

| Gap allowed | dictionary | typo table | records | chunks | whole lists | reads left | worst query | extra bytes |
|---|---|---|---|---|---|---|---|---|
| none (now) | 97.9 | 55.0 | 64.9 | 14.0 | 18.0 | 100 % | | |
| 0 (touching) | 83.6 | 18.9 | 62.8 | 5.8 | 17.9 | 75 % | 89 % | none |
| 16 KB | 77.9 | 18.9 | 61.7 | 5.8 | 16.7 | 72 % | 84 % | 83 KB |
| 64 KB | 66.7 | 18.9 | 59.5 | 4.9 | 16.0 | 66 % | 79 % | 647 KB |
| 256 KB | 52.9 | 18.9 | 56.5 | 4.0 | 15.0 | 59 % | 76 % | 3.3 MB |
| 1 MB | 38.9 | 18.8 | 52.4 | 3.3 | 13.2 | 52 % | 73 % | 14.7 MB |

Rounds stay as they are in every row: bundling joins reads of one round.

- **My guess about the dictionary was wrong.** No dictionary block is read
  twice, in a round or later, and the blocks are not neighbours: the terms
  one edit away from a word are spread over the whole dictionary (an edit
  early in the word changes where it sorts). Only at a gap of 1 MB, at
  10 MB of extra bytes a query, do they come down to 39.
- **What bundles for nothing is the typo table and the posting chunks**:
  reads that touch each other, 55 to 19 and 14 to 6, with no extra byte.
  That is a quarter of all reads of a heavy query.
- **A third is reached only at a gap of 64 KB** (34 % fewer reads for 15 %
  more bytes), and half is not reached at any size worth its bytes.

Against the mark set for building it (the same answers on every set, and
at least a third of the reads of the heavy queries): the free version saves
25 %, under the mark. The 64 KB version meets it by one point, on a gap
picked after seeing the table. So it is not built; the table stands.

## Records read for candidates that fail (a count only)

Per heavy query, mean: 64.9 record reads, of which about 5 in the areas
and the strict pass, 26 in the one-typo pass, 16 in the fuzzy pass and 17
in the pass that ignores the town; 4.2 answers come back. So about 55
record reads a query are for candidates that do not become answers. That
is the upper limit of what a check on the posting entry could save; how
many of them the entry could really rule out (it holds a 16-bit town key,
the position and a name signature) needs a counter in the code and is not
counted here.

## What would cut the dictionary reads

Not bundling. The fuzzy pass reads the typo table to find the terms one
edit away, then one dictionary block per term to find where its list is.
If the typo table's row carried the list's place and length, the
dictionary would not be read at all in that pass: about 60 to 90 reads of
a heavy query. That is a change of the index format (a larger typo table)
and belongs to a world build, with marks first.

## Earlier candidates, for the record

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

Point 1 is measured above (the dictionary does not bundle). Point 2 is not
wanted before a live test shows the cost is felt. Point 3 is counted above
as an upper limit.

## After the deploy (2026-12-24 22:25 UTC)

The Worker with the read counter, the patience rule and the joined reading
on by default is deployed. The same 40 heavy queries again, live. What I
expected was written down first.

| | before | after |
|---|---|---|
| Logical reads, median | 249 | 23 |
| R2 requests, median | 73.5 | 2 |
| Edge cache hits / misses, median | 6.5 / 166 | 19 / 2 |
| Time, median / 95th / worst | 4.4 s / 8.4 s / 11.2 s | 0.64 s / 1.0 s / 1.3 s |
| Queries that fell back from the lookup object | 6 (of the first 7) | 1 (the first) |

Two causes, and only one is the deploy:

- **25 of the 40 are split names.** With the joined reading on, their
  logical reads went from 258 to 16 (median). That is the deploy.
- **The other 15 read as much as before** (239 logical reads) and still
  went from 3.4 s to 0.8 s. That is the edge cache: 209 of their reads were
  answered from it, because the first run put those blocks there 16 hours
  earlier. A first-time query of this kind is as slow as before. The time
  figures above are therefore not what a new slow query costs.

Patience rule, live: in this run only the first query fell back. In five
single queries just after the deploy, two timed out at 400 ms, the third
did not ask (the pause after two failures), the fourth and fifth were
answered by the object in about 70 ms. Queries land on different copies of
the Worker, each with its own count, so this fits the rule but does not
prove it; a clean test still needs a cold object on demand.
