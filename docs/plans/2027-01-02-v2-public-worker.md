# V2 public Worker checks

The comparison used isolated version previews pinned to the verified
December [world index](https://github.com/brad-richardson/overture-geocoder/actions/runs/53124746993).
They had no V1 origin, no edge cache and separate rate limiter namespaces.
The live deployment stayed pinned. Timings are from one HTTP/2 client in
Boston. The pending state-only build and the later postal aliases need
their own comparisons.

## Autocomplete

Open a fresh preview, check the index on `/health`, then issue eight
simultaneous suggestions with limit 5. Use successive prefixes of New York
from three through eight characters, skipping the trailing space after New,
then Amst, Amste and Amster. Repeat after 1.5 seconds.

* On 712c5eca, seven cold responses were HTML 500s. One succeeded.
* On 91b49838, all eight cold requests succeeded in 483–549 ms. All eight
  repeats succeeded in 18–49 ms.
* On a0af8cb5, first start a suggestion for New and cancel after 45 ms.
  Start the eight requests 20 ms later. All succeeded in 336–403 ms.
  Repeats took 21–34 ms. All 51 public route checks also passed.

The Worker now publishes a fully loaded directory per generation. Each
waiter uses its own timer. One shared task can finish even if its original
client disconnects. Check for a stale request before reading its page.

## Memory and failures

On diagnostic preview 96387ddc with the 8 MiB cache, replay four simultaneous
cold reverse calls, eight mixed calls, two pairs of expensive misses and
the four misses together. The miss cases are 2, 3, 6 and 8 (zero based) in
`missing-house-number-cases-v1.json`. All 20 returned 200. Peak reported
Wasm linear memory was 103 MiB, excluding JS. The longest request took
32.94 seconds. This is a small test, with the initial directory fix before
the final cancellation check. Recheck with the new index and edge writes
before deciding on an overload threshold.

The old shared 120/minute allowance could run out while typing. The new
240/minute suggestion allowance supports an average of four requests per
second. Keep a separate 60/minute allowance for full queries, reverse and
IDs. These are starting values for an anonymous, low-volume beta. Monitor
429s by group, especially for shared IPs.

In local Wrangler with the regional Ohio index, 240 suggestions across
the direct and compatibility routes succeeded. All forms then returned
429 with Retry-After 60. Submitted search and point reverse still returned
features. A mock V1 stalled before headers and during a body. The two
dependent routes returned JSON 502 in about five seconds, while independent
search, autocomplete and point reverse succeeded. The Worker routes CI
job exercises the failure cases locally without contacting V1.
