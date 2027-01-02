# V2 operating budget

January 2, 2027. A map client that sends five suggestions per submitted search
and some reverse lookups could cost **about $8.48/month at 100,000 requests
per day** on a dedicated Workers Paid account. The recent test mix at the same
volume projects to **$22.13**. Submitted searches accounted for 96% of the
observed V2 R2 attempts. Debounce typing, send full searches only on submit
and bound retries. These estimates do not establish throughput or a spending cap.

## Reproduce the estimates

Run [the calculator](../../scripts/proto_costs.py) offline from the repository root.
Every HTTP request counts separately, including retries.

```sh
python3 -m scripts.proto_costs
python3 -m scripts.proto_costs --daily 100000 --copy-days 37 --storage-rate 0.015
python3 -m scripts.proto_costs --ops 190 --cpu-ms 200
```

USD for 30 days, two world copies and one stage/verification cycle. All columns
except the last assume a dedicated account with the $5 plan and all allowances.

| Requests/day | Map client | Search-heavy | Stress | Map client, shared account |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | $7.20 | $7.20 | $7.20 | $7.78 |
| 100,000 | $8.48 | $22.13 | $36.11 | $13.26 |
| 1,000,000 | $63.75 | $199.53 | $338.61 | $70.64 |

- **Map client** assumes 75% autocomplete, 15% submitted search and 10%
  point reverse. At 100,000/day, the $8.48 includes the plan, $2.20 of
  storage, $1.08 of reads and $0.20 of CPU. Additional requests and writes
  fit the plan allowances.
- **Search-heavy** keeps the measured proportions across those three
  routes. The sample includes deliberate stress tests and monitoring.
- **Stress** keeps the map mix but uses each route's observed p95 R2
  attempts (3, 169, 9) on *every* call and raises search CPU to 200 ms.
  An extreme workload of only 190-attempt, 200 ms CPU searches reaches
  $220.56/month at 100,000/day.
- **Shared account** estimates incremental spend with the plan already
  paid, allowances exhausted and no room in existing rounded R2 units.
  Subtract $4.50 if the upload fits an unused Class A allowance. Check
  remaining account allowances before budgeting alongside V1.

## Evidence and cache sensitivity

The [dashboard counters](monitoring.md#worker-counters) cover the V2 custom
hostname from January 1 at 14:48 UTC to January 2 at 14:48 UTC, including
traffic before [#316](https://github.com/brad-richardson/overture-geocoder/pull/316).
Sum `_sample_interval` and `_sample_interval * (double5 + double6)` by route.
These weighted totals include retries, failures and metadata operations.
The ten estimated search timeouts are included. Logical reads can hit caches
or merge into one range request, so they would misprice storage access.

| Route | Samples | Estimated requests | R2 attempts | Attempts/request | Assumed CPU ms | Marginal USD/1k |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Autocomplete | 114 | 129 | 103 | 0.80 | 5 | $0.00069 |
| Submitted search | 340 | 420 | 9,552 | 22.74 | 50 | $0.00949 |
| Point reverse | 86 | 88 | 268 | 3.05 | 20 | $0.00180 |
| ID and division reverse | 10 | 10 | 0 | 0 | 5 | $0.00040 |
| Map client | — | — | — | 4.31 | 13.25 | $0.00212 |
| Search-heavy | 540 | 637 | 9,923 | 15.58 | 36.74 | $0.00664 |

The marginal column applies list rates before allowances, rounding, storage
and build costs. ID and administrative reverse exclude work delegated to V1.
The scenarios exclude those routes, health checks and unrelated account usage.
For other mixes, supply the weighted means with `--ops` and `--cpu-ms`.

- Grouping by whether any edge or memory hit occurred, average attempts
  went from 1.42 without a hit to 0.41 with one for autocomplete, and 4.09
  to 2.42 for reverse. Search went from 18.23 to 23.84. Expensive searches
  have more chances to record a hit. This comparison cannot isolate the cache
  effect. A separate paired test with the edge cache disabled averaged
  71.7 range attempts across 40 deliberately difficult searches, excluding
  metadata. A fully warm map workload with zero R2 calls (`--ops 0`) would
  cost $20.55/month at one million/day if CPU held constant.
- CPU means are assumptions. The platform returned quantiles across 3,167
  invocations including previews. The dashboard measures wall time, which
  includes storage waits. With `--cpu-ms 100` the map estimate rises to
  $115.80/month at one million/day. Compare actual billed CPU and bucket
  counts over a longer release cycle before revising the budget.

## Storage, builds and rates

The [verified December manifest](https://github.com/brad-richardson/overture-geocoder/actions/runs/53206439294)
contains 30 files totaling 64,487,214,815 bytes (60.06 GiB). Model decimal
GB and sum each day's peak number of full copies. At current list rates,
storage after the free tier costs $1.02 for one copy, $1.30 with seven days
of overlap, $2.20 for two full copies or $2.26 if a third candidate also
occupies one day. Include failed uploads and protected rollback data in
`--copy-days` separately from `--builds`.

[R2 Standard](https://developers.cloudflare.com/r2/pricing/) rounds average
daily peak storage up to GB-months and each operation class up to millions.
Monthly allowances are 10 GB-months, one million Class A writes/listings and
ten million Class B reads. Extra units cost $0.0185, $4.50 and $0.36
respectively. Existing pay-as-you-go subscriptions from before January 1
retain $0.015/GB-month until March 15, 2027. Standard has no egress fee.

With [8 MiB transfer parts](https://docs.aws.amazon.com/boto3/latest/reference/customizations/s3.html),
the 30 files imply 7,707 chunks. The model adds initiation/completion for
14 multipart uploads and four control operations. Verification adds 30
download HEAD requests and 60 HEADs for the two metadata snapshots. With
three control reads, that gives about 7,739 Class A and 7,800 Class B
operations per build before retries, about $0.038 at proportional rates.
Optional [inspection and promotion](release.md) add about 34 reads each.
Inspecting an older receipt also streams the 30 files once and repeats
the metadata checks.
Standard [GitHub-hosted runner compute](https://docs.github.com/en/billing/concepts/product-billing/github-actions)
is free in public repositories. Check artifact and cache storage separately.

[Workers Standard](https://developers.cloudflare.com/workers/platform/pricing/)
includes ten million requests and 30 million CPU ms, then $0.30 and $0.02
per additional million, respectively. [Analytics Engine](https://developers.cloudflare.com/analytics/analytics-engine/pricing/)
reports billing has not started. Recheck before scaling. At its published
future rates one point per request would add $5 at 30 million requests with
the full paid allowance. Prefer a billing email alert to an account-wide
hard cutoff that could interrupt V1. Track R2 separately.
