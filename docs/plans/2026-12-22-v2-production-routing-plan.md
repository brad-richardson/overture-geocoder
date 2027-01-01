# Serving v1 and v2 from geocoder.bradr.dev (plan only)

Date: 2026-12-22. Status: **plan; nothing here is deployed.**

Goal (Brad): v1 and v2 answer side by side on the bare `geocoder.bradr.dev`.
v1 paths (`/search`, `/reverse`, `/id/:gers_id`, `/health`) stay exactly as
they are; v2 lives under `/v2/`.

## Today

- `geocoder.bradr.dev` is a Worker custom domain of the v1 Worker `geocoder`.
  The zone has no Worker routes.
- v1 answers 404 for everything under `/v2/` (checked 2026-12-22: `/v2`,
  `/v2/`, `/v2/forward?q=boston`, `/v2/reverse?lat=1&lon=1`). Nothing of v1
  lives there, so the prefix is free.
- The v2 prototype is a separate Worker, `geocoder-v2-proto`, with its own
  bucket and its own rate limiter.

## Option A: a route `geocoder.bradr.dev/v2/*` on the v2 Worker (recommended)

How it works, from Cloudflare's routing docs: routes "take precedence if
configured on the same hostname" as a custom domain, and among routes the most
specific pattern wins. So `/v2/*` goes to the v2 Worker and everything else
still reaches the v1 Worker through its custom domain. The DNS record already
exists, so no DNS change is needed.

- **v1 is not touched**: no code change, no redeploy, and v1 code never runs
  for a `/v2/` request. A broken v2 deploy can only break `/v2/`.
- **Rollback**: delete the route (one line out of the v2 Worker's
  `wrangler.toml` and `wrangler deploy`, or delete the route in the dashboard).
  `/v2/*` then falls back to v1's 404, as today.
- **Rate limits**: each Worker keeps its own limiter, so a flood on `/v2/`
  cannot use up v1's allowance. Before production the v2 limits should be set
  to match v1's per-IP values (the prototype's 600 per minute is for testing).
- **Edge cache**: a Worker reached by a route on the zone can use the Cache
  API, which `workers.dev` cannot.
- **Not stated in the docs**: that a route may be added on a hostname that is
  another Worker's custom domain. The docs describe exactly this arrangement
  (a route Worker in front of a custom-domain Worker), but the first test
  should be on `geocoder-v2.bradr.dev`, not on the production hostname.

## Option B: the v1 Worker passes `/v2/` on through a service binding

- Needs a v1 code change and a v1 redeploy to start, and another to undo.
- Every v2 request runs v1 code first; a mistake in that forwarding code is a
  v1 outage risk, and the binding makes the v1 deploy depend on the v2 Worker
  existing.
- No extra request fee and no added latency (per Cloudflare), and one shared
  rate limiter would be possible. Those are its only advantages.

Option A is the one where v2 cannot break v1 or force a v1 redeploy.

## Steps for option A, when the time comes

1. v2 Worker answers `/v2/forward` and `/v2/health` (today it also answers
   `/health`, which on the shared hostname belongs to v1 and never reaches it).
2. Rehearse on `geocoder-v2.bradr.dev`: a custom domain on one Worker and a
   `/v2/*` route on another, to confirm the precedence in practice.
3. Record the v1 baseline with `scripts/v1_check.py`.
4. Add the route to the v2 Worker and deploy it. Rollback command, written
   down beforehand: remove the route line and `wrangler deploy` in the v2
   Worker's directory.
5. Re-run the v1 check at once and again over the next hour: zero errors and
   zero result differences, latency in its usual range. Roll back on any
   difference.
6. Deploy the v2 Worker from its own workflow, never from the v1 deploy job, so
   a merge to `main` that redeploys v1 does not touch v2 and the reverse.

## Monitoring

- v1: `scripts/v1_check.py` against the saved baseline, the weekly cold-start
  smoke and Workers analytics for `geocoder` (unchanged).
- v2: Workers analytics for the v2 Worker (requests, errors, CPU, wall time),
  its response headers (reads, time in storage), and a scheduled run of the
  accuracy sets.
- Search text stays out of logs, as in v1 (observability off).

## What the lookup object changes in this plan

Since this plan was written the prototype gained a second Worker,
`geocoder-v2-lookup`, whose Durable Object holds the small lookup files (see
`2026-12-22-v2-lookup-object.md`). For production that means:

- **Two v2 Workers, still nothing in v1.** The v2 search Worker has a binding
  to the lookup Worker. v1 has no binding to either, so option A's promise
  holds: v2 cannot break v1 or force a v1 redeploy.
- **Deploy order.** The lookup Worker first, the search Worker second (its
  binding needs the other to exist). Removing goes the other way round.
- **Monthly switch.** After the new index is in R2: load a new object named
  by the new index version (about 9 minutes, about 550,000 rows written),
  check it complete, then point the search Worker at the new version. The
  object answers only for the version it was loaded from, and the search
  falls back to R2 whenever the object does not answer, so a skipped or
  half-finished load slows queries but cannot mix versions or break them.
  Wipe the old object after the same waiting period v1 uses for its old
  shards. Cost per switch: about 1.1 million rows (written plus deleted)
  against 50 million included, and about $0.05 a day while two copies exist.
- **What to watch.** The share of lookups that fell back to R2 (the search
  Worker counts them per request; in production this should go to an
  analytics counter, since the headers are not kept); the object's storage
  (7.06 GB now; the limit is 10 GB per object, so a release that grows the
  lookup files by 40% needs a second object); rows written per month (should
  be one load's worth); requests and errors of `geocoder-v2-lookup`.
- **Removing it.** Take the `LOOKUP` binding out of the search Worker and
  deploy it (queries then read R2 for everything), then
  `wrangler delete --name geocoder-v2-lookup`. If the object is simply
  forgotten, it costs its storage, about $0.41 a month.

## Smart Placement: how it would be tested (not switched on)

One object and one bucket live in one region, so a far user pays the distance
on every round. Smart Placement lets Cloudflare run the Worker near what it
calls most, so the distance would be paid once per query. To test it without
touching the Worker people use:

1. Deploy a second copy of the search Worker under another name with
   `[placement] mode = "smart"`, same bucket and same lookup binding.
2. Far callers: small test objects placed in Western Europe and Asia-Pacific
   (as in the far-object measurement) each send the same 100 queries to both
   copies, nothing cached, order rotated, and report in-Worker time and their
   own total time. A Durable Object's outgoing request enters Cloudflare near
   the object, so it stands in for a user there.
3. Smart Placement decides from traffic and needs time to settle; check the
   `cf-placement` response header to see whether a request ran near the
   caller or near the data before reading any number.
4. Compare total time per region for the two copies, and the same from
   Boston to make sure near users lose nothing.
5. Afterwards delete the second copy and wipe the test objects.

Cost of the test: a few thousand requests; nothing lasting.

## Before any of this

The v2 numbers have to be good enough (first-time latency is about 0.8 s
median today), the index has to be rebuilt on each release by a workflow, and
`CLAUDE.md` and the README must stop saying `/v2/*` returns 404.

## Rehearsal on the prototype hostname (2026-12-22)

Done, without touching v1 or its routes:

- `geocoder-v2.bradr.dev/v1/search`, `/v1/reverse`, `/v1/id/<id>` and
  `/v1/health` are passed through by the prototype Worker to the live v1
  (GET and HEAD only; anything else under `/v1/` is 404, POST is 405). The
  bodies are byte-for-byte what v1 returns directly (four requests compared).
  The answer carries `X-Served-By: v1 (passed through by the v2 prototype)`.
- `/v2/forward` on the same hostname is the prototype.
- v1 before and after: 53 requests, 0 errors, 0 differences.

What this does and does not show. It shows clients one hostname with both
versions under a prefix, and it gives the Explore page one origin to try. It
is not how production would work: here v1's answers travel through the v2
Worker, so v1 sees Cloudflare's address instead of the person's (its rate
limit and its location bias both use that address), and each v1 request costs
a v2 Worker request. In production v1 keeps the bare paths and serves them
itself.

Not done, and left for Brad: the routing test proper. It needs a second
Worker with a route `geocoder-v2.bradr.dev/v2/*` beside the custom domain, to
see in practice that the route wins for `/v2/*` and everything else still
reaches the Worker that owns the hostname. That adds a route to the zone and
a second Worker, which nobody has approved. It takes about ten minutes and is
removed afterwards with `wrangler delete`.

To remove the pass-through: delete the `/v1/` arms and `V1_ORIGIN` in
`crates/geocoder-proto-worker/src/lib.rs` and deploy.

## The lookup object now also holds the name table

`names.bin` (52 MB) is a sixth file tied to the index version. The monthly
switch builds it with `proto-names <index-dir>` (43 s) after the index, uploads
it with the rest, and loads it into the new version's object before the
Worker's `INDEX_PREFIX` moves. If it is missing the Worker reads it from R2;
if it is absent from the index altogether the Worker searches as before.
