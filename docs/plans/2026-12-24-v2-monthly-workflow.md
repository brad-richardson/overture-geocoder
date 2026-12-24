# The v2 monthly build as a workflow (2026-12-24)

File: `.github/workflows/v2-monthly-build.yml`. It has not been run. It can
only be started by hand, and only once the file is on the default branch;
it has no schedule and no push trigger.

## What Brad sets up, and nothing more

| What | Name | Value |
|---|---|---|
| Secret | `V2_PROTO_R2_ACCESS_KEY_ID` | access key id of the R2 API token below |
| Secret | `V2_PROTO_R2_SECRET_ACCESS_KEY` | its secret access key |
| Secret | `V2_PROTO_R2_ENDPOINT` | `https://<account id>.r2.cloudflarestorage.com` |
| Environment | `v2-switch` | with one required reviewer (Brad) |

The R2 API token: permission **Object Read & Write**, applied to the one
bucket `geocoder-v2-proto`. No other bucket, no admin permission, no
Cloudflare API token. The workflow writes only under `candidates/` in that
bucket, lists what it wrote, and never deletes.

## What it does, in order

1. **Secrets.** If one of the three is missing, the first step of the first
   job stops with the missing names. Nothing is fetched or built.
2. **The box.** A box larger than 16 square degrees is refused (see below).
3. **One Overture release** (`scripts/proto_release_check.py`). The release
   built is the one v1 serves, read from v1's `/health`. A release named by
   hand that differs stops the build, as does a part of the release that is
   no longer in Overture's public bucket. The index carries the result as
   `release-manifest.json`. Tried today: with no release named it answers
   2026-11-18.0 and passes; with 2026-12-16.0 named it stops.
4. **Build** on a standard runner with `--drop-input`, time limit 5 h 30 min.
5. **Checks**: unit tests, the named forward checks (default box only), one
   reverse query.
6. **Upload** to `candidates/<release>.<run id>/`, then every file's size is
   compared with the listing.
7. **The stop.** Only if `switch` was ticked: the job waits in environment
   `v2-switch` until the reviewer approves. If the environment has no
   required reviewer the job fails instead of going on.
8. **Switch**: writes `candidates/current.json`, which names the candidate.

## What does not fit yet

- **The world.** The fetch copies each theme whole before projecting it
  (road segments: 92 GB), and the build's two large files stay on the
  runner's disk until the upload (about 101 GB at once, against 86 GB free).
  Needed: the fetch in parts, and staging to the bucket while building (the
  interface is there, the object-store side is a stub). The steps after the
  build (names, pointers, reverse files) read the records back and must
  become jobs of their own. Until then the workflow builds a box.
- **The switch changes nothing that is served.** Today's Worker takes its
  index prefix from its configuration, and the small lookup files are loaded
  into the lookup objects with an admin token. Neither is in the workflow,
  and the key Brad agreed to does not allow them. Step 8 writes the pointer
  only.
- **Order with v1.** Because the release is v1's, v2's build runs after
  v1's monthly build has switched (the 25th), not before.
- **Addresses.** The world indexes so far use the 2026-07-22 address files on
  this machine; from the public release they are untested at world size.
