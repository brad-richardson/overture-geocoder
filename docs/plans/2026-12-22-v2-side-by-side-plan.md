# v1 and v2 side by side on geocoder.bradr.dev (draft, not carried out)

Date: 2026-12-22. Status: **draft for Brad. Nothing here is deployed, and no
step is taken without his word.** It builds on
`2026-12-22-v2-production-routing-plan.md` (why a route and not a
pass-through) and adds what that plan left open: monitoring, rollback, cost
per month and the monthly release.

## What the public sees

| Path on `geocoder.bradr.dev` | Served by | Changes |
|---|---|---|
| `/search`, `/reverse`, `/id/:gers_id`, `/health` | v1 Worker `geocoder`, as today | none |
| `/v2/forward`, `/v2/health` | v2 search Worker, through a route `geocoder.bradr.dev/v2/*` | new (404 today) |

v1 keeps its custom domain. The route is on the v2 Worker, so v1 is not
redeployed, v1 code never runs for `/v2/`, and v1 has no binding to anything
of v2.

## Order of steps

Each step has its own check and its own way back. Steps 1 to 3 change nothing
on the production hostname.

| # | Step | Check | Way back |
|---|---|---|---|
| 1 | Routing test on `geocoder-v2.bradr.dev`: a throwaway Worker gets the route `geocoder-v2.bradr.dev/v2/*` beside the prototype's custom domain | `/v2/x` reaches the throwaway Worker, every other path the prototype | `wrangler delete` the throwaway Worker |
| 2 | Production copies of the two v2 Workers under their final names (`geocoder-v2`, `geocoder-v2-lookup`), on `workers.dev` only, with v1's per-IP rate limits and observability off | all five accuracy sets live, equal to the local run case for case; 150 find-nothing queries within the give-up limit | `wrangler delete` both |
| 3 | v1 baseline: `scripts/v1_check.py`, three runs an hour apart | 0 errors, 0 differences in each | none needed |
| 4 | Add the route `geocoder.bradr.dev/v2/*` to `geocoder-v2` and deploy it | v1 check at once, then every 10 minutes for an hour; `/v2/health` answers; `/health` is still v1's | remove the route line, `wrangler deploy` in the v2 Worker's folder (about 20 s); `/v2/*` is then v1's 404 again |
| 5 | A week of watching (next section) before anyone is told the address | the thresholds below | as step 4 |
| 6 | README and `CLAUDE.md` stop saying `/v2/*` is 404; the Explore page may point at `/v2/forward` | | revert the text |

The prototype (`geocoder-v2-proto`, `geocoder-v2.bradr.dev`) stays as the
place to try things; production is never the first place a change runs.

## Monitoring

What is watched, where it comes from, and the level at which someone acts.

| What | Source | Normal today | Act when |
|---|---|---|---|
| v1 errors | Workers analytics for `geocoder`; `scripts/v1_check.py` (53 requests) | 0 | any error in the check, or the error rate above its last-30-days level |
| v1 result differences | `scripts/v1_check.py` against `benchmarks/v1-baseline-*.json` | 0 of 53 | any difference outside a v1 release day: roll the route back first, look second |
| v1 latency | the same check | p50 66 to 75 ms, p95 74 to 680 ms over today's twelve runs (the p95 is a cold start of one of 53 requests) | p50 above 150 ms in two runs in a row |
| v2 errors | Workers analytics for `geocoder-v2` (5xx share), and a counter written by the Worker | 0 in 5,343 set queries | 5xx above 0.5% over an hour |
| v2 latency p50 / p95 | a counter per request with the in-Worker time (Workers Analytics Engine; no search text); client-side from the scheduled set run | first time 467 / 1669 ms, repeated 14 / 36 ms | first-time p95 above 2.5 s over a day |
| v2 falling back to R2 | the Worker counts lookups that the lookup object did not answer | 0 | above 1% over an hour (the object is missing, unloaded or of another version) |
| v2 accuracy | scheduled weekly run of the five sets against production, compared case for case with the release's local run | equal | any case that differs |
| Cost | Cloudflare billing, monthly; R2 bucket size; object storage | next section | bucket above 200 GB or an object above 9 GB |

Two things have to be built for this: the per-request counter (Analytics
Engine binding in the v2 Worker, a few lines) and a scheduled workflow that
runs `v1_check.py` and the sets and fails loudly. Neither exists yet. Search
text stays out of every log, as in v1.

## Rollback

| What went wrong | Action | Time | Effect |
|---|---|---|---|
| v2 misbehaves, v1 fine | redeploy the previous v2 Worker version (`wrangler rollback`), or switch `INDEX_PREFIX` back to the previous index | under a minute | `/v2/` back on the last good state |
| v2 has to go altogether | remove the route line and deploy the v2 Worker | under a minute | `/v2/*` is v1's 404, as today |
| anything at all changes for v1 | the same: remove the route. v1 itself is never redeployed as part of a rollback | under a minute | the hostname is exactly as before step 4 |
| the lookup object fails | nothing to do at once: the search reads R2 instead (slower, same answers). Then reload the object | about 10 minutes | first-time latency roughly doubles meanwhile |

Written down before step 4 and kept in the v2 Worker's `wrangler.toml` as a
comment: the route line, the previous `INDEX_PREFIX`, and the previous
`LOOKUP_TYPOS_OBJECT` value.

## Cost per month

v1 is unchanged. What v2 adds, at today's traffic (160,710 requests in 30
days) and at ten times that, at list prices:

| Item | Size | Per month |
|---|---|---|
| Index in R2 | 80 GB at $0.015 | $1.20 |
| Lookup objects | 9.0 GB at $0.20, 5 GB included | $0.80 ($1.80 with no allowance) |
| Queries, if every request were a v2 search | 0.16 million at $4.70 per million | $0.75 at list; $0 inside the plan's allowances |
| The same at ten times the traffic | 1.6 million | $7.50 at list; about $2.90 after allowances (17 million R2 reads against 10 million included, $2.63; 2.9 million object calls against 1 million included, $0.28) |
| Second copy for seven days around a release | 89 GB for 7 of 30 days | $0.70 |
| Loading the new lookup objects | about 700,000 rows a release | $0 inside the allowance; $0.70 at list |
| **Together** | | **about $2.70 a month; about $4 with every allowance already used** |

Repeated queries cost one Worker request and no R2 read ($0.50 per million).
The build itself runs on GitHub Actions or on this machine; Cloudflare is not
charged for it apart from the upload, which is free.

## At each monthly Overture release

v1 keeps its own workflow (`rebuild-r2-shards.yml` on the 25th) and is not
part of this. v2 follows on a different day, so that a v1 result difference
on its release day is never confused with v2.

| # | Step | Time | Notes |
|---|---|---|---|
| 1 | Build the index from the new release | 35 to 45 minutes on this machine for the index; extraction from Overture before it | a build that does not finish changes nothing: the old index keeps serving |
| 2 | Local run of the five sets on the new index against the old | about 15 minutes | **gate: no set loses.** Expected names can move with a release (as "Space Needle" did for v1): a case whose record was renamed or removed is listed and judged by hand, not counted as a loss |
| 3 | Size check | seconds | every lookup object under 9 GB; any single file's offsets in 64 bits (the 32-bit fault of 2026-12-22) |
| 4 | Upload under a new prefix `index-v<n>-<release>/` | about 8 minutes for 80 GB | beside the old one; nothing is overwritten |
| 5 | Load the new lookup objects, named by the new prefix | about 10 minutes | the old objects keep answering for the old prefix |
| 6 | Point the **prototype** at the new prefix; run the five sets live | about 45 minutes at the rate limit's pace | **gate: equal to the local run case for case.** This is the step that found the 32-bit fault |
| 7 | Point production at the new prefix (`INDEX_PREFIX`, one deploy) | under a minute | way back: the previous prefix, one deploy |
| 8 | Seven days later, if nothing was switched back: delete the old prefix and wipe the old objects | | the same waiting time v1 uses; deletion stays a separate, deliberate step |

If a release makes a lookup file too large for one object: the loader already
takes a list of files per object, so the dictionary and the typo file move to
objects of their own (the typo file is the one that grows; at 5.0 GB today it
has room for about twice its size). Past 10 GB for one file, that file is
split by row range over two objects, which needs a small change in the Worker
(pick the object by row number) and has not been built.

If Overture publishes no new release, the step-1 job ends without doing
anything, as v1's does.

## Open before any of this

- The decisions already with Brad: the API default for typeahead, the wider
  typeahead, removal of the v7 index.
- A workflow that builds the v2 index on a runner. Today it is built on this
  machine only; whether this builder fits a standard runner's memory and
  disk has not been measured.
- The per-request counter and the scheduled checks named under Monitoring.
- The routing test of step 1, which adds a route to the zone and has not been
  approved.
