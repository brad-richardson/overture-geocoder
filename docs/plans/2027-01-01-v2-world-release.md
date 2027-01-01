# Experimental V2 world build and recovery

[First integrated split trial](https://github.com/brad-richardson/overture-geocoder/actions/runs/53094621670)
at [88ab797](https://github.com/brad-richardson/overture-geocoder/commit/88ab797339c90c8e1966083ab272bbec57f588f7).
This is a disposable build with no remote index publication. The manual
release workflow has no schedule. The default branch already has a manual entry point with the same file
name. Select the experimental ref explicitly to use its world workflow.
The [first verification run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53124746993)
was started with the following command.

```sh
gh workflow run v2-monthly-build.yml --ref v2/local-iteration -f operation=verify -f release=2026-12-16.0
```

The command requests a new build and R2 staging. It cannot activate it. V1 releases and routing remain independent.

## Running the disposable trial

On the experiment branch `v2/local-iteration`, include the following line
in the push tip's commit body to opt in.

```text
World trial: integrated-split
```

The release job checks V1's advertised Overture release against every
required source theme. The runner builds all themes, numbered addresses,
postcodes, a single global search index, one-page suggestions and reverse
lookup. Reverse address coverage includes only points with both street
and number. This run does not rebuild the V1 GERS ID database. The optional
base-to-place name join remains outside the trial.

The split format requires a compatible reader. Full search omits the old
three-character posting lists. Autocomplete uses its own directory and
pages. House-number blocks carry conservative extents and the reverse pass
produces an address occupancy grid. Keep the grid, suggestions, full search,
reverse files and metadata together. Never edit an existing generation.

## Reading a run

Open the index job summary and download `v2-metrics-RUN_ATTEMPT` (the run
ID and attempt are separated by an underscore). The artifact expires in
14 days. It contains only files available when the job reached cleanup.
A runner loss, timeout or full disk can prevent cleanup.

* `pressure.jsonl` records the cumulative low points for free disk and
  available RAM, plus peak swap per step. The sampler checks every two
  seconds, writes every minute and once on exit. Use the lowest
  `min_free_MiB` across all steps to judge runner headroom. Do not sum
  per-step high water marks.
* `stages.log` records stage time, CPU, peak RSS, counts, progress,
  check results and file sizes. Compare RSS with available memory because
  mapped files also count toward RSS. Consult the failed step's Actions
  log for a traceback and the sample and per-country breakdowns.
* `forward-report.json` identifies cases by suite and array position.
  Compare row by row only if `cases_sha256` agrees. Inspect rank changes,
  read rounds and storage categories for expensive misses. Logical reads
  are independent of network latency and cache hits.
* `index-manifest.json` and `index/meta.json` describe the generation.
  Compare record and point counts, per-file sizes and checksums. Source
  data changes can move scores. Compare with the
  [two forward runs](2026-12-31-v2-integrated-forward.md) on the same
  release. A green build does not enforce a minimum relevance score.

## Before allowing a V2 switch

1. Check the V2 Worker accepts both the currently served index and the new
   format. Keep `INDEX_PREFIX` pinned to a known-good immutable index.
   Set `FOLLOW_V2_RELEASE=1` only on the experimental Worker that should
   follow the pointer. Omit the variable or set it to zero to pin manually.
   Keep `V1_ID_PIN` unset unless the exact V2 prefix and V1 build have
   been verified together.
2. Configure the three V2-only secrets named in `v2-monthly-build.yml`
   for the experimental bucket `geocoder-v2-proto`. Configure required
   reviewers on the `v2-switch` environment. Before a real switch, test
   the account's conditional put behavior, large multipart transfer,
   verification time and hosted Worker memory during a generation change.
3. The manual operation `verify` builds and stages a fresh world index.
   Every attempt claims `candidates/RELEASE.RUN.ATTEMPT/` once. A new
   runner downloads all 30 files, verifies their sizes and SHA-256 hashes
   and runs local API checks before writing a receipt. A failed upload
   leaves an unreferenced prefix. Retry with a fresh attempt.
4. The operation `activate` builds and verifies its own candidate. Review
   that run's evidence before approving the environment. The switch
   checks the receipt and uses a conditional write of
   `candidates/active-v1.json`. A competing switch invalidates the
   staged candidate. If that happens, inspect the current pointer and
   start a new attempt. Do not force a write.
5. Check `/health` and the `X-Data-Version` headers on autocomplete,
   submitted search and reverse. Each request uses one prefix. Warm
   isolates refresh after 60 seconds and can use the last successful
   value for up to five minutes on refresh failure. A cold isolate with
   an unreadable pointer fails closed. A missing pointer or explicit null
   uses the configured fallback.

## Rollback

Select `rollback` and supply the exact active prefix, including the final
slash, as `rollback_from`. After environment approval this restores the
previous verified prefix, or the configured fallback for the first
activation. Check the same headers after the refresh window. If the pointer
is unreadable, pin the experimental Worker manually. The workflow does
not delete older generations, incomplete uploads or abandoned attempts.
Review retention and storage cost before enabling a recurring build.

## Evidence before publication

A 442,435,548-byte Dutch test index with 869,766 records and 4,114,079
reverse points completed a local simulated round trip, checksum verification,
public route probes, nine known-answer checks, activation and rollback.
Fault injection covered interruption, same-size corruption, rejected
canaries, stale switches and rollback. This exercise used local storage.

A Boston replay compared 1,100 ordered result arrays with the unsplit
reader and found no differences. Across 100 address queries per group,
empty-box reads fell from 5,623 to zero with the grid loaded. Nearby
boxes fell from 6,692 to 5,128, wrong postcodes from 5,321 to 5,213 and
misspelled house queries from 7,092 to 7,049. The last two remain expensive.

A local Wasm Worker with two small fixtures served concurrent requests
across a live pointer change and rollback without restarting. Responses
kept consistent version headers, body versions and address availability
through both 60-second refresh windows. This does not establish memory
headroom with two world generations resident.
