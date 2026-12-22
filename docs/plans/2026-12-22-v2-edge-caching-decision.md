# v2 prototype: edge caching on a custom domain (decision note)

Date: 2026-12-22. Status: **open, Brad's decision. No DNS change has been made.**

## The decision

Whether to give the prototype Worker (`geocoder-v2-proto`, now on `workers.dev`)
a hostname under `bradr.dev`, so that it can keep index blocks in Cloudflare's
edge cache.

## Why it comes up

Measured on 2026-12-22 from the BOS data centre, 400 queries, in-Worker time:

| Case | p50 | p95 |
|------|-----|-----|
| Nothing cached (`cache=0`) | 1006 ms | 2753 ms |
| Same query repeated, lands on an isolate that has the blocks | about 0 ms | n/a |
| Same query repeated, lands on another isolate | same as uncached | same as uncached |

The Worker already keeps 16 MB of recently read blocks in memory, but only 31%
of immediate repeats found every block there and 36% found none: Cloudflare
spreads requests over several isolates, and each has its own memory. A cache
shared by all isolates in a data centre is the Cache API, and Cloudflare
documents it as functional only for Workers on a custom domain.

## What it would need

1. **DNS**: one new hostname in the existing `bradr.dev` zone, for example
   `geocoder-v2.bradr.dev`, attached to `geocoder-v2-proto` as a Worker custom
   domain. Cloudflare creates the record and the certificate when the route is
   deployed. `geocoder.bradr.dev` and the v1 Worker are not touched.
2. **Code** (prototype Worker only): look each block up with `cache.match`
   under a made-up URL per block (index version, file, offset, length) before
   reading R2, and `cache.put` it afterwards. Blocks are stored as whole 200
   responses, because the Cache API cannot store partial (206) responses. The
   key includes the index version, so a new build never serves old blocks.
3. **Nothing else**: no change to the bucket, no public bucket, no cache rules.

The alternative, a public R2 hostname behind Cloudflare's CDN with tiered
caching, is not suitable as the index stands: the CDN caches whole objects up
to 512 MB, and the index files are up to 30 GB. It would mean splitting every
file and exposing the bucket publicly.

## Cost

- Custom domain and certificate: no charge.
- Cache API: Cloudflare's pricing pages list no charge for it. Calls count
  toward the Worker's per-request subrequest limit (1,000 on the paid plan;
  a query makes about 16 to 45 reads, so two cache calls per read fits).
- Each cache hit saves one R2 read (Class B, $0.36 per million), so cost goes
  down slightly, not up.

## Expected latency

- **Repeated and overlapping queries in the same data centre**: should approach
  the in-memory result above, plus the cache lookups. Cache lookup time from a
  Worker has not been measured here; that is the first thing a test would
  establish. Six lookups run at a time, like R2 reads.
- **First-time queries: no change** (about 1 s median). The cache is per data
  centre, is not shared between data centres, and drops entries that are
  seldom read. Explore traffic is light and global, so most long-tail queries
  will still read R2. Blocks shared by many queries (dictionary blocks for
  common words, top lists, area rows) are the likely steady gain.

## Recommendation

Worth a test, because the cost is nil and the change is one hostname that can
be removed again (delete the custom domain from the Worker). It is not the fix
for first-time latency: that is set by the number of R2 reads per query and
their slow tail (median read 193 ms, 90th percentile 442 ms; a round of reads
takes as long as its slowest read), and is being worked on separately.

Rollback: remove the custom domain from `geocoder-v2-proto`; the Worker keeps
working on `workers.dev` with its in-memory cache only.
