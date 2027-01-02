# V2 world releases

The [manual workflow](../../.github/workflows/v2-monthly-build.yml) manages
the experimental bucket only. Its default operation is `verify`. The
checked-in Worker has `FOLLOW_V2_RELEASE=0`, so the configured `INDEX_PREFIX`
still determines which data the public experiment serves. Switching the
pointer does not change that pin, deploy a Worker or update V1.

| Operation | Builds a world index | Changes the V2 pointer | Inputs |
| --- | --- | --- | --- |
| `verify` | Yes | No | Optional `release`, defaults to V1's Overture release |
| `activate` | Yes | After approval | Same as `verify` |
| `inspect` | No | No | `candidate`, exact verified prefix |
| `promote` | No | After inspection and approval | `candidate`, exact verified prefix |
| `rollback` | No | After approval | `rollback_from`, exact current pointer prefix |

On January 2, 2027, the `v2-switch` environment had one configured
reviewer. Self-approval and administrator bypass were allowed. The job
checks for a populated review rule. This setup allows a single maintainer
to operate the service. It does not guarantee independent review.

## Review and promote an existing candidate

1. Take the prefix, including the trailing slash, from the successful
   verification job. Check the original run's source revision, resource
   margins, quality report, regression checks and manifest. The run ID
   and attempt are the last two numeric components of the prefix.
2. Confirm the correct reader on an isolated preview with that exact
   index. Run the [public probes and baseline](monitoring.md#check-the-live-api).
   Compare answer quality and memory with the pinned generation. Verify
   that the previous generation and configured fallback remain readable.
3. For a read-only rehearsal choose `inspect`. For a real change choose
   `promote` directly. It runs inspection again before requesting approval.
   Use a reviewed workflow revision. Supply only the candidate prefix.

   ```sh
   gh workflow run v2-monthly-build.yml --ref main -f operation=inspect -f candidate="$PREFIX"
   ```

4. Before approving the `v2-switch` job, compare the inspection summary
   against the build's `world/index-manifest.json` artifact. Check the
   prefix, revision, active predecessor and canonical manifest digest.
   Compute the digest from the parsed JSON, since artifact whitespace
   differs from the staged manifest.

   ```sh
   python3 -c 'import json,sys; from scripts.proto_publish import digest; print(digest(json.load(open(sys.argv[1]))))' world/index-manifest.json
   ```

5. The approved job rechecks V1 release alignment, the stage claim, the
   verification receipt and the inspected object versions. A conditional
   write updates only `candidates/active-v1.json`. A competing switch,
   including a switch away and back, invalidates the stage claim. Stop and
   review stale candidates. Never overwrite a claim or force the pointer.
6. On an isolated Worker following the pointer, wait at least 60 seconds
   for refresh. Check `/health`, `X-Data-Version` and GeoJSON versions on
   autocomplete, submitted search and reverse. Repeat the public probes
   and check V1 health and V1's 404 for `/v2/search`. A warm isolate can
   use its last good pointer for up to five minutes during a read failure.

## Rollback

Select `rollback` with the **current** pointer prefix in `rollback_from`.
Verify the intended previous prefix in the switch record before approval.
The job rechecks the target and conditionally restores it. The first
activation rolls back to a null pointer, which selects the Worker fallback.
Rollback remains available during V1 outages. Check version convergence
and the same probes again. A corrupt target, missing receipt or older
receipt without a recorded snapshot blocks restoration. Keep a known-good
manual pin for recovery.

## Cost and limits

New receipts bind the manifest and stage claim to all 30 file sizes and
ETags observed before and after full byte verification. Inspection and
promotion each use 30 metadata checks plus the release records. For an
older receipt that names only the manifest digest, inspection also streams
all index bytes and checks SHA-256 in 8 MiB chunks before approval. This
costs roughly one index download and needs no local index copy. The
approved job rechecks metadata only. ETags detect changes. They do not
replace the original checksums or enforce immutability. Keep every
candidate prefix write-once and retain the active, previous, pinned,
fallback and pending generations. There is no automatic cleanup.

Local fault tests cover promotion, rollback, stale approval, corruption
and missing evidence. Still rehearse a hosted switch and rollback under
mixed traffic on a separate Worker, including memory during overlap of
two world generations, before enabling pointer following publicly.

## Review storage offline

Use `python3 -m scripts.proto_retention inventory.json state.json` to
estimate bytes to hold and bytes worth reviewing. This command reads
local JSON only. It cannot remove or modify objects.

Use a fresh, complete `list-objects-v2` JSON result for the entire
`geocoder-v2-proto` bucket. Include all pages with each object's
`Key`, `Size` and `LastModified`. Partial listings are unsafe. Prepare
`state.json` from the deployments and Actions runs at the same time.
Replace the example values below.

```json
{
  "bucket": "geocoder-v2-proto",
  "deployed": ["candidates/2026-12-16.0.53206439294.1/"],
  "pointer": null,
  "pending": ["candidates/2026-12-16.0.53309948014.1/"],
  "rollback": [],
  "failed": []
}
```

* Confirm every serving or preview Worker's actual `INDEX_PREFIX`,
  including every fallback, in `deployed`. The checkout alone cannot
  establish that list. Use `pointer: null` only if the object is absent.
  Otherwise include the actual JSON from `candidates/active-v1.json`,
  even if its `prefix` is null. Both active and previous are protected.
* Include all in-progress, queued for approval and still-under-review
  generations in `pending`. List additional rollback targets in
  `rollback`. Only put confirmed abandoned failed runs in `failed`.
* The default seven-day buffer uses the newest object in each generation.
  Only old, unreferenced complete layouts or explicitly failed uploads
  with recognizable contents qualify for review. Unknown keys, other
  roots and ambiguous layouts stay on hold. The report checks object
  names and sizes without authenticating their contents. A missing
  reference or stale export can invalidate a report. Confirm all
  references again before making any retention decision.
