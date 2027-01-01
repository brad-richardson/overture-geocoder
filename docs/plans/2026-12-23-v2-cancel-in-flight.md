# Cancelling typeahead requests in flight (2026-12-23)

Typeahead stays on by default. What was built so that a keystroke does not leave
work running for text nobody waits for any more, and what it measured.

## What the platform does (checked, not assumed)

- Cloudflare's docs: `request.signal` fires `abort` when the client disconnects,
  by default from compatibility date 2026-11-17, before that with the flag
  `enable_request_signal`. The prototype's date is 2026-05-01, so the flag is
  set in `wrangler.toml`. R2 binding reads take no signal: a read under way
  cannot be aborted, the code can only start no more.
- Measured on the prototype, a slow query (300 to 600 reads) aborted after
  300 ms:
  - HTTP/1.1 socket closed from Python: the Worker ran to its end, 200, all
    reads. The disconnect was not seen at all.
  - HTTP/2 (curl), plain handler: the platform stopped running the request
    (12 to 99 of the reads had started). The handler was never told and never
    reached its end.
  - HTTP/2, search under `ctx.waitUntil`: the handler is told (signal aborted
    258 to 600 ms into the request), stops, answers 499 after 11 to 21 reads.
    Same on `workers.dev` and on the custom hostname.
- HTTP/3 was not tested (this machine's curl has none). Browsers behind a proxy
  that speaks HTTP/1.1 to Cloudflare may behave as the first case.

## What was built

- **Search core** (`Index::set_stop`): asked before every storage read, every
  pass and every batch of scoring. Once it says the client has gone, reads
  already under way finish, nothing new starts, and `search` answers `STOPPED`
  (`/v2/forward`: 499).
- **Worker**: the search runs under `waitUntil` with `request.signal` as the
  stop; `cancel=0` leaves a request running to its end (for measuring).
- **Shared work is not the client's**: the load of the lookup tables runs under
  `waitUntil` on behalf of the isolate, and every request, the one that began
  it included, waits for it. Checked live: a request that began a reload was
  aborted after 300 ms, and the next request got the tables after 0 to 561 ms
  of waiting, six of six, no 503. The block cache only ever receives finished
  reads.
- **Page** (`/`): asks as you type; a keystroke waits 120 ms, then aborts the
  question before it (AbortController); a late answer never replaces a newer
  one. `?cancel=0` sends every keystroke and aborts nothing; `?trace=name`
  names each request so `/diag?trace=1` can say what became of it (no query
  text is kept).

## Typing trace

20 queries (places, addresses, with a town; 434 keystrokes, 64 words) typed in
a real browser at 80 to 250 ms a key, on `workers.dev` (no edge cache of
answers), v8 index.

| | every keystroke, nothing cancelled | debounce and cancel | same, fresh isolates |
|---|---|---|---|
| requests sent | 414 | 340 | 340 |
| answered / aborted by the client | 414 / 0 | 71 / 269 | 78 / 262 |
| server: ran to the end / stopped | all seen / 0 | 67 / 245 | 79 / 236 |
| storage reads, whole trace | 24,200 | 5,098 | 5,607 |
| storage reads per typed word | 378 | 80 | 88 |
| storage reads per query | 1,210 | 255 | 280 |
| last keystroke to answer, p50 / p95 | 643 / 2,265 ms | 705 / 2,374 ms | 1,030 / 2,488 ms |
| answered requests over 4 s | 19 | 0 | 0 |
| slowest answered request | 7,043 ms | 2,254 ms | not taken |
| 503s / 429s | 0 / 0 | 0 / 0 | 0 / 0 |
| Worker memory header, highest | 151 MB | (old isolates) | 60 MB |

Server figures are of the requests whose isolate answered `/diag?trace=1`
(87 to 94%), scaled to all. A stopped request had started 14 reads on average
and was told 292 ms in (median). The last-keystroke time includes the 120 ms
wait and did not get better: the last question costs what it costs. What
changed is everything before it: a fifth of the reads, a third of the memory,
and no request left running past four seconds.

A first attempt at the "before" run without pacing ran into the prototype's own
rate limit (120 a minute): typing without cancelling is also what trips it.

## The four-second give-up

Not built, and on this trace not needed once cancelling works: the 19 requests
over four seconds were all half-typed text that the next keystroke had already
replaced. Of the questions somebody waited for, the slowest took 2.5 s. It
would still be the answer for a single slow last question; this trace had none
over four seconds.

## Not checked

- HTTP/3, and clients behind an HTTP/1.1 proxy.
- More than one person typing at once into one isolate.
- The edge cache of answers on the custom hostname (the trace ran without it).
- Whether a request the platform stops without telling (the plain handler)
  gives its memory back: 45 of them moved no isolate's memory figure, which
  only says nothing large leaked.
