# V2 search latency prototype comparison

Local experiments against 8a0446a7. No release, deployment or planet build.
Codex reviewed the reader. Claude Fable and Gemini Neon independently
reviewed an architecture and measurement brief. Both external reviews
favored parsing, placement and retry caching and questioned the value of
packing extra bits. The tail measurements make packing worth a second look.

## Suggested order

1. Fix ambiguous house numbers and skip redundant typo reads. Confirm the
   Brazil change against current data before including it. No rebuild.
2. Try flushing complete immutable blocks after a timeout in a private
   Worker. Compare search placement separately, keeping autocomplete local.
3. Use the existing grouped postal city option on the next candidate.
   Compare the packed summary against that candidate before adopting a
   new format. No other index earned a build yet.

## Joint replay

Use the [service baseline](2027-01-02-v2-search-baseline.md) local V10
world snapshot, which predates the hosted December address data. Replay
query text with limit ten, exclude four invalid requests and compare the
complete ordered feature arrays. Counts are logical reads. The last two
columns are totals over fixed subsets defined by baseline cost and result.

| Reader | Total, 6,358 | p99 | Local rounds | 24 empty above 70 | 250 nonempty above 100 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Current | 180,879 | 216 | 29,468 | 3,755 | 44,054 |
| Number order | 180,401 | 216 | 29,454 | 3,530 | 43,801 |
| Guarded parsing and simple typo skip | 178,007 | 216 | 29,391 | 3,488 | 43,143 |
| Same plus modeled packed summary | 173,352 | 185 | 29,271 | 2,799 | 39,201 |

Two answers changed. After ordinary strict matching fails on a street
starting with digits, try its trailing number as the house number before
typo recovery. Require the full street, number and explicit locality.
Bačka Topola gained the exact house from empty (250 → 25 reads).
Maldonado gained the exact house from a different street 405 m away
(283 → 30). These corrections contribute to the totals. Keep new probes
within the existing work budget and cancellation checks when porting.

Only try a leading zero on a seven-digit Brazilian CEP after a strict miss.
Require Brazil, the full street, house number and stored house postcode.
Guard against contradictory known postcodes in the ignored-locality pass.
A synthetic eight-digit fixture improved from 48 to 4 reads and two wrong
codes stayed out with the guard. The older world snapshot already accepts
the short code, so it cannot validate that change.

An additional 1,041 cases covered 560 viewbox, bbox, proximity and building
queries, 281 adjacent transpositions, 120 unrelated address boxes and 80
appended postcodes (seed 315). All returned arrays matched. Total reads
were 61,849 → 59,567 → 56,428 for current, guarded parsing with the simple
skip, and adding the summary. One box cost one extra read with the simple
version. No query cost more in either replay with the combined summary.
These fixtures are deliberately challenging and do not estimate traffic mix.

## What each additional index buys

**Typo filtering.** Skip a word's typo lookup when only that word drives
retrieval or an unknown word already consumes the permitted miss and the
other words must match exactly. Alone this saved 2,394 reads on V10.
Delaying lookups until a candidate needs them saved 2,262 and added 16
rounds. A hybrid helped on typo-heavy inputs but increased rounds on 76
world queries versus 25 for the simple skip with summary, without parsing.
The separate layer mask saved just 54 of 61,932 reads regionally.

**Packed word summary.** Encode the original three bit positions in 18
bits and use the other 46 for the union of name signatures over a term's
postings. A missing required bit can rule out the term before fetching its
dictionary block. Keep final verification. The world model computed the
union from local postings outside read accounting for inline candidates,
as if already stored. It cannot predict CPU, R2 bills or wall time.

A real Netherlands build on 870,624 rows verified all 2,742,005 packed
entries. The typo table remained 87,744,160 bytes. One local indexing run
per variant took 4.64 and 4.85 s with about 202,000 KiB peak RSS and
0.15 GB scratch each. The simple skip plus summary saved 7.1% of reads
on 1,600 regional cases with unchanged answers. The simple skip alone
saved 5.3%. A new reader must support both formats before publishing
packed data. The old reader rejected the new marker. Check Worker memory,
build headroom and hosted requests before committing to the change.

**Coverage and aliases.** On 6,085 affected source queries from two
clipped US samples, grouped postal aliases admitted every intended street
group and none after substitution of a different nearby town. ZIP expansion
still admitted the original group on 6,068 controls and a 30 km centroid
window on all 6,085. These are candidate checks, not final false positives.
The [prior integrated trial](2027-01-01-v2-postal-alias-trial.md) cut
Westerville's missing-house lookup from 80 to 13 reads regionally.

Two extra indexes mapped state, city or ZIP, and street to document IDs.
The exact composite used 132,496 bytes for 5,026 documents and compressed
locality pages about 102,210. City routing was ambiguous on 343 queries,
ZIP routing on 631. Both still require number and record verification.
The Westerville query lacks a state. Defer until unresolved structured
queries justify these dependencies. The spatial test evaluated window
membership only. Existing postings already have spatial ordering.

**Trie and minimal automaton.** On 144 regional probes the trie reproduced
the vocabulary within one edit. The regional typo files fell from about
87.8 MB to 2.94 MB with a flat directory. For long ASCII tokens, merging
ranges with a 256 KiB gap and 1 MiB cap took modeled requests from 9.42
to 2.96 but transfer from 105 to 1,815 KiB per token. An 8 KiB gap cost
25.5 requests. Sparse negative prefixes did better. Minimizing the actual
world prefix graph brought estimated directory size from 12.94 to 4.41 MB
including offset arrays. It chose identical regional pages, leaving the
transfer problem intact. No planet leaf build or ranking test.

**Scheduling.** Strict readings already precede typo recovery. Trying
the four cheapest eligible strict parses first saved 2.7% of reads but
changed 854 ordered lists, with unchanged first results. Suppressing
typo passes above 16 and 48 reads changed 53 first results and lost 15
nonempty responses. Reject these shortcuts. The trials did not implement
a fully resumable scheduler or rebuild postings in Hilbert order.

## Why location matters

On the hosted Westerville sample Boston's first measured request had 257
edge hits and 40 range attempts (3.67 s). Chicago had zero edge hits and
195 attempts (15.02 s). Seattle timed out twice with zero edge hits.
For the Serbian query, Chicago and Seattle attempted 187 and 188 ranges
respectively but took 9.86 and 16.93 s. Warmth explains some of the gap.
These observations cannot isolate storage distance or scheduling.

A local Wasm fault test stalled storage after five successful reads. On
timeout, flush only complete immutable blocks under the existing 96-block
and 2 MiB caps. Both versions returned 503 around 20 s. The retry went
from zero to five edge hits and 11 to six range attempts. Check background
memory, write churn and reuse before enabling it.

The placement prototype passed 36 local route checks. Using uncached
Boston preview times plus a hypothetical 100 ms hop puts three hard
searches at 10.94–14.00 s, about five seconds slower on average than
warm Chicago. At 1.5 times the backend duration two time out again.
Run a paired private placement trial on the same index with cold and warm
requests, ordinary controls, and per-site timing, cache hits, storage
attempts and timeouts. Keep a single deadline and quota decision. Leave
autocomplete, reverse and IDs at ingress.
