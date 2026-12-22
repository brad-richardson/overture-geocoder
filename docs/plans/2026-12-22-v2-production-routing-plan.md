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

## Before any of this

The v2 numbers have to be good enough (first-time latency is about 0.8 s
median today), the index has to be rebuilt on each release by a workflow, and
`CLAUDE.md` and the README must stop saying `/v2/*` returns 404.
