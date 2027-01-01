# Separate V2 autocomplete and submitted search

Local work on 2027-01-01, following the [first suggestion trial](2027-01-01-v2-portable-suggestions.md). The [API guide](../api/README.md) describes the new defaults. The changes here affect the experimental V2 checkout only. There was no deployment, Actions run or world build.

## What changed

`/v2/search` now searches the full index by default. Clients previously relying on implicit typeahead must switch to `/v2/autocomplete`. Both return GeoJSON and report the mode. The old explicit true flag on search routes to the same suggestions, including HTTP 501 when the index lacks them. The diagnostic `/v2/forward` still supports comparisons on old indexes. A release intended for typeahead needs the optional suggestion build.

The Worker looks up a directory by immutable index prefix. A cold suggestion reads meta.json, suggest.idx and at most one range of suggest.bin. Concurrent requests share directory initialization. A load error leaves the next request free to retry. A missing marker disables suggestions for that release. A corrupt directory fails suggestions independently of submitted search. The first submit still pays for loading full search tables. The local CLI opens its full index at startup.

In local Wrangler with no lookup binding, 51 public, 48 diagnostic and 48 empty-bucket checks passed. The simulator returned JSON 429 with Retry-After under load. Separate test runs avoided sharing one minute's rate allowance. A fixture with just the three suggestion files served 72 requests with six concurrent clients and returned 503 on submit as expected. A second test that disconnected twelve initial clients still served all 72 subsequent requests.

On the same seed-302 sample as the first trial, payloads and feature counts matched for all 72 requests. Peak reported Wasm linear memory during suggestions fell from 45 to 3 MiB. Median logical page size was 20,757 bytes. The two local cold-start replays had client medians of 69 and 41 ms, p95 of 126 and 60 ms. Compare the earlier 42 and 221 ms with caution. Local scheduling and simulated storage vary. Measure hosted sessions through first submit before claiming a latency win.

## Can the full index drop its old autocomplete lists?

A read-only scan of the existing V10 terms.dict found 187,723 leading prefix keys (byte 0x01), accounting for 378,942,307 of 1,113,403,032 postings. The first following list starts at offset 10,641,012,896 in postings.bin. That is 9.91 GiB of existing file space. Actual peak runner disk also depends on stage overlap, temporary runs, uploads and the new suggestion files.

For a local comparison, take records within west -71.29, south 42.21, east -70.88, north 42.54 from V10, repack referenced number blocks, then build twice with 200,000 entries per sort run. In a disposable builder only, omit the call to extend record_terms with prefix3_term. Keep all 28 bytes per posting, all word lists, the fuzzy index and the same reader.

| Boston area, 208,437 records | Control | Without prefix lists |
| --- | ---: | ---: |
| Postings | 1,244,904 | 690,344 |
| Posting file, bytes | 35,044,504 | 19,415,988 |
| Index including numbers, bytes | 133,479,048 | 116,977,065 |
| Sort runs | 7 | 4 |
| Peak work files reported by builder, rounded GB | 0.05 | 0.03 |
| Logical reads across 800 submissions | 19,903 | 19,903 |

All 800 ordered feature arrays matched, including 148 empty answers. With Python Random(116), sample 100 POIs then 100 streets with names of at least five characters from the source order. For each use the name, delete character three, and separately use the exact name with its layer and bbox -71.16,42.32,-71.0,42.43. Draw 100 address blocks with the same minimum name length. Query the first number with street and locality, then with street and wrong postcode 99999 restricted to addresses. Per-query reads can move with dictionary page boundaries even when total reads agree.

The builder remains unchanged. Next try a versioned opt-in profile that requires the suggestion files and guards the diagnostic and old reader paths. Compare multilingual queries, aliases, typos near dictionary page boundaries and hard boxes. Measure constrained peak disk and memory including external sorting of suggestions. Only then consider removing the four-byte prefix signature, which changes the binary layout.

## Can minor roads fit in one read?

In a separate disposable builder, remove only the street prominence cut in suggest/build.rs. Use the same 14-city and scattered sample as the first trial, keeping scores, page sizes and summaries unchanged. The files grew from 87,734,461 to 183,727,749 bytes including the directory. Entries grew from 518,397 to 1,013,451. No second page was needed.

Run `scripts/proto_suggest_checks.py ROWS.tsv URL --mixed-nearby` for each variant. This mixes layers and moves the ranking point 0.018 degrees in latitude, roughly 2 km. Each cell counts exact IDs in the first five results. Short names use the whole name in the ten-character column.

| Target | Current, six | Broader, six | Current, ten | Broader, ten |
| --- | ---: | ---: | ---: | ---: |
| Roads below 150, 100 cases | 0 | 65 | 0 | 92 |
| Other roads, 200 cases | 164 | 164 | 193 | 193 |
| Selected POIs, 200 cases | 166 | 163 | 187 | 188 |

With exact location and an explicit layer, minor roads reached 70 and 94. The regional sample has much less competition than the world. Test common prefixes and multilingual names under higher density. Try separate local pages only if the single-page approach loses too many local candidates. The current builder sorts in memory. Bound this before widening coverage globally.

## Review priorities

1. Make unattended updates recoverable. The current candidate pointer does not switch the configured Worker. Give each attempt a unique immutable prefix. Verify a manifest and sample queries before activation. Exercise interruption, a corrupt object, retry, rollback and an in-flight reader locally. Keep V1 independent.
2. Reduce expensive failed searches by ruling out impossible matches early. Try per-term layer information for typo candidates and conservative block extents for hard address boxes. A street centroid can fall outside the box even when a house is inside. Preserve valid neighbors, postcode semantics and soft location preferences. Replay real misses and successful queries before choosing an encoding.
3. Score structured address correctness alongside exact ID and distance. The written-address fallback accepted 356 of 357 synthetic colocated wrong-street answers with the expected number and a different ID. That measures the scorer. Add street, unit, postcode and multipart-number controls before interpreting gains from ranking changes.
4. Try duplicate grouping at presentation time with separate IDs preserved. Compare against co-located businesses. Keep global fuzzy merging and deletion of rare typo keys out of the build until their recall cost is understood.
