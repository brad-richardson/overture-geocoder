# First-time speed on numbered and written forms: where the time goes (2026-12-22)

Measured only; nothing changed. The live prototype Worker, index v8, each
query asked once with every cache off (`cache=0`), 80 cases drawn from
each of three sets, half a second apart. The Worker's read log gives the
start, duration and kind of every storage request.

## The figures

| | Plain addresses | Numbered streets | Written addresses |
|---|---|---|---|
| Worker time, p50 / p95 | 679 / 1,083 ms | 826 / 1,546 ms | 781 / 5,527 ms |
| Reads, p50 / p95 | 22 / 39 | 35 / 59 | 22 / 329 |
| Rounds of requests, p50 / p95 | 5 / 10 | 10 / 17 | 5 / 16 |
| Answered in the strict pass | 80 of 80 | 80 of 80 | 74 of 80 |
| Dictionary reads per query (mean) | 9.0 | 16.6 | 16.2 |
| Whole lists read | 2.4 | 4.7 | 3.0 |
| Record blocks | 1.9 | 3.6 | 6.9 |
| House-number blocks | 1.4 | 2.1 | 2.2 |

One request, p50 / p95: to the lookup object 17 / 47 ms; to R2 for a
list 213 / 461 ms, a record block 216 / 459 ms, a house-number block
266 / 534 ms. No time is spent outside the reads.

## Where it goes

**Numbered streets (+150 ms at the middle, +460 ms at p95).** The extra
readings ("5th", "Fifth", "5") cost in three places:

1. The dictionary is asked one reading after the other: 8 rounds to the
   lookup object against 3. Each is only 15 ms, so about 75 ms in all.
2. The lists of the other forms are read in rounds of their own, after
   the first form's: 2 rounds of list reads at the middle and 4 at p95,
   against 1 and 2. Each round is one R2 read of 110 to 600 ms. This is
   the larger part of the tail: the slowest case spent 1,140 ms in four
   list rounds one after the other.
3. More streets qualify, so the house numbers are read for 7 or 8 blocks
   at once, and the round lasts as long as its slowest read: 600 to
   900 ms in the three slowest cases, against 230 to 350 ms for one
   block.

**Written addresses.** At the middle they cost what a plain address
costs. The p95 is six cases of 80 that find nothing in the strict pass
and go through the later ones: 290 to 513 reads and 6.3 s at the middle.
They are the kinds already known to fail (a postcode with no town, a
British street with no number). The variants themselves are not the cost.

## Proposals, in the order I would try them

1. **Read the lists of all forms of a reading in one round.** The forms
   are known before the first list is read. Expected: the 2 to 4 list
   rounds become 1 to 2; about 100 ms at the middle and 300 to 500 ms at
   p95 for numbered streets. The reads stay the same in number, so R2
   cost does not change. Risk: more requests at once, and a round is as
   slow as its slowest.
2. **Ask the dictionary for all readings in one round.** About 60 ms off
   every numbered query. Small, safe.
3. **House numbers in two steps when many streets qualify:** the three
   best-ranked blocks first, the rest only if the number is in none of
   them. Fewer reads in the common case and a shorter round; one more
   round when the right street ranks below third. Needs the sets to say
   how often that is.
4. **The written tail is the give-up decision,** not the readings: a
   limit on reads for a query that has found nothing (measured before:
   p95 of find-nothing queries 3.6 s) and, in the next index, the
   postcode as a place, which turns most of these six into strict-pass
   answers.
5. **The next index removes the cause:** with one stored form per word
   the numbered readings go away, and a numbered street costs what a
   plain address does (679 / 1,083 ms here).

Not proposed again: a second copy of a slow read in flight, and reading
ahead in the strict pass. Both were measured earlier and did not pay.

## What was done, and what it gave (added the same evening)

Proposals 1 and 2 were built. Proposal 1 was partly a misreading of the
read log, and the gain is smaller than estimated above.

**What the log really showed.** The lists of all forms of a reading were
already read in one round. The list reads that follow one another are
the rings of a window around the town in a long list (each ring is read
only if the last one held too few matches) and, after them, the top of
the list. The rings depend on each other and stay as they are.

**What now goes out together** (switch `together=0` restores the old
order, for timing):

- the words of every form of the query ("3rd" beside "third") are looked
  up in one round, not one word after the other;
- the top of a long list is read beside its windows, not after them (it
  is read whenever the place named is a whole region or country);
- the pair lists of a reading are looked up together.

**Identical answers, identical reads.** All seven sets, 5,840 cases,
local, the whole answer compared byte for byte and the reads per case:

| Set | Answers that differ | Cases with more reads | Rounds p50 / p95, before → after |
|---|---|---|---|
| Written addresses, 397 | 0 | 0 | 5 / 13 → 5 / 11 |
| Missing house number, 100 | 0 | 0 | 5 / 8 → 5 / 7 |
| Numbered streets, 293 | 0 | 0 | 9 / 14 → 6 / 8 |
| Addresses, 900 | 0 | 0 | 4 / 9 → 4 / 7 |
| Feature in place, 1,250 | 0 | 0 | 3 / 8 → 3 / 6 |
| Divisions, 900 | 0 | 0 | 3 / 6 → 3 / 6 |
| Places, 2,000 | 0 | 0 | 4 / 8 → 4 / 8 |

(The local server now gives way once per read, so that its count of
rounds means what it means on a Worker; it undercounts the window rings.)

**Time, live.** One read from R2 varies by hundreds of milliseconds from
one minute to the next, so before and after were measured as pairs: each
of 100 queries asked both ways, in alternating order, caches off.

| Form | One after the other, p50 / p95 | Together, p50 / p95 | Saved per query (median) |
|---|---|---|---|
| Numbered streets | 717 / 1,385 ms | 667 / 1,448 ms | 49 ms, faster in 54 of 100 |
| Plain addresses | 558 / 1,282 ms | 620 / 1,125 ms | none (−21 ms; the rounds did not change) |
| Written addresses | 544 / 2,698 ms | 598 / 2,782 ms | none (7 ms) |

So: about 50 ms at the middle for numbered streets, nothing measurable
elsewhere, nothing at p95. The rounds that went away were the cheap ones
(15 to 20 ms each, to the lookup object). The expensive rounds are the
R2 reads that depend on each other: window rings, then records, then
house numbers.

**Proposal 3, house numbers for the three best streets first: not
adopted.** Built behind `numbers_first=3`, off by default. The addresses
set loses one case from the first ten (887 → 886; first place unchanged
in all sets, 883 / 292 / 89 / 368). The gain would have been small in
any case: 64% of numbered queries read one block of house numbers
already, and the reads fall by 2.3% (numbered) and 1% (addresses).

**What would move the tail,** from the same logs: fewer rings (start the
window at the size the town's own extent suggests, which the area row
already holds), and the next index's stored forms, which remove the
extra readings altogether.

