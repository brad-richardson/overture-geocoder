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
4. **Build** on a standard runner, time limit 5 h 30 min: each part of the
   release is fetched just before the stage that reads it and dropped after
   it; the rows are dropped once the records are written; the build stops
   after the build proper (`--build-only`). Upload to
   `candidates/<release>.<run id>/`, then every file's size is compared with
   the listing.
5. **The steps after the build**, one job each, one at a time: the job
   fetches only the files its step reads, runs it, and uploads what it
   wrote (table below).
6. **Checks**: the candidate is fetched whole (a box fits), then the named
   forward checks (default box only) and one reverse query.
7. **The stop.** Only if `switch` was ticked: the job waits in environment
   `v2-switch` until the reviewer approves. If the environment has no
   required reviewer the job fails instead of going on.
8. **Switch**: writes `candidates/current.json`, which names the candidate.

## Fetch in parts (`scripts/proto_fetch_area.py`)

One local file per source file of the release, holding only the columns the
build reads; a part with nothing in the box leaves a marker, so an
interrupted fetch goes on where it stopped. Road segments are fetched
without geometry and only where they have a name. What the world's themes
come to with only those columns, estimated from one file in 5 to 16 of the
2026-07-22 files on this machine:

| Theme | As stored | Needed columns only |
|---|---|---|
| Road segments | 71.2 GB | about 11.7 GB (less still with unnamed ones left out; not measured) |
| Places | 11.2 GB | about 7.4 GB |
| Addresses | 21.9 GB | about 20.0 GB |
| Divisions and their areas | 4.8 GB | whole |

With `DROP_FETCHED=1` the build script drops each theme after its last
reader, so the disk never holds more of the release than one theme: at most
about 20 GB (addresses) beside the rows written so far.

Checked on the Randstad box against the fetch as it was: see the result at
the end of this document.

## The steps after the build (`scripts/proto_after_build_step.sh`)

Checked on the trial area (9.9 million records): the build proper, then each
step in a folder holding only the files the script lists for it, gives 27
of 27 files byte for byte equal to the build in one go. (The first try
failed: the accel tool also wrote the pointers and so needed the records;
it now has `--lists-only`.)

| Step | Reads (world v10 sizes) | Writes | Disk at once, estimate | Trial area: time, peak memory |
|---|---|---|---|---|
| accel | dictionary 0.9, postings 31.3, areas 0.4 GB | 3.5 GB | 36 GB | 0.1 s, 0.8 GB |
| names | records 28.4 GB | 0.05 GB | 29 GB | 2 s, 1.8 GB |
| pointers | records 28.4 GB | 0.3 GB | 29 GB | 4 s, 1.8 GB |
| reverse | records 28.4, numbers 13.7 GB | 5.2 GB, and 8.6 GB of sorted runs while it works | 56 GB | 65 s, 3.2 GB |
| tables | two tables, 10 MB | the same, compact | under 1 GB | 0.1 s |

All are under the 86 GB a standard runner had free. The peak memory figures
are mostly pages of the files being read, which the system gives back under
pressure; what a step holds of its own is small (reverse: a buffer of 16
million points, about 0.4 GB, whatever the size of the index). **Not
measured for the world**: I tried each step on world index v10 under a
12 GiB limit and the permission check on this machine blocked the run, as
it blocks the world build; it waits for Brad's word like that one.

## What the upload while building needs (not written; the stub stands in)

The build writes every output once, front to back, through one interface
(`Staging::create(name)` gives a writer). Today that is a local folder. The
real one, for the two large files (records 28 GB, postings 31 GB for the
world) and equally for the small ones:

1. **S3 multipart upload to R2**: create the upload, send parts in order as
   the writer fills them, complete it on close, abort it on any error.
   Part size 64 MiB (10,000 parts allow 640 GB a file); memory is one part
   per file being written, two or three at a time.
2. **Request signing** (SigV4, region `auto`) with the same three secrets
   the workflow already names. No other permission: creating, sending and
   completing parts are object writes in the one bucket.
3. **Retries**: each part again on a failed or timed-out request, with a
   pause that grows; the build stops after a set number, and the upload is
   aborted so no half object stays.
4. **Proof**: the writer counts bytes and keeps a checksum per file; after
   the build a listing must show every file with that size (as the workflow
   already does for the folder upload), and the checksums go into the
   index's manifest.
5. **Where the code lives**: native only (the Worker never writes). Either
   an HTTP client and a signing crate in the build tool, or the build tool
   handing each output to `aws s3 cp - s3://…` on a pipe, which needs no new
   dependency and is on every runner; the second is the smaller step.
6. **A test before it is trusted**: the trial area built with the real
   staging into `candidates/` and compared byte for byte with the folder
   build. That is an upload with the key, so it needs Brad's yes.
7. **In the bucket**: a rule that removes unfinished multipart uploads after
   a day (R2's own default is seven days).

With it the build job's disk is the rows and the work files (about 41 GB for
the world by the estimate in the sizing document), and the steps after the
build already fetch what they read from the bucket.

## What does not fit yet

- **The world**, for three reasons that remain. (1) The build's two large
  files stay on the build job's disk until the upload: about 101 GB at once
  against 86 GB free, until the upload while building is real (above).
  (2) The address export sorts 430 million rows in one statement: 23.8 GB of
  memory and 66 GB of spill on this machine; it needs a sort in runs, as the
  build got. (3) Nothing of the world has run on a runner: the fetch's time
  from there, and the build's on 4 cores, are unknown.
- **The switch changes nothing that is served.** Today's Worker takes its
  index prefix from its configuration, and the small lookup files are loaded
  into the lookup objects with an admin token. Neither is in the workflow,
  and the key Brad agreed to does not allow them. Step 8 writes the pointer
  only.
- **Order with v1.** Because the release is v1's, v2's build runs after
  v1's monthly build has switched (the 25th), not before.
- **Addresses.** The world indexes so far use the 2026-07-22 address files on
  this machine; from the public release they are untested at world size.

## Result: fetch in parts against the fetch as it was (Randstad box)

The box built twice from the public release 2026-12-16.0 on this machine:
the fetch as it was (each theme whole, 885 MB kept), and in parts with
`DROP_FETCHED=1` (1 MB left at the end; the work folder never held more
than one theme).

| Compared | Result |
|---|---|
| Record ids in the rows | 5,581,538 in both, none only in one |
| Places, buildings, addresses (as sets of rows) | equal |
| Divisions | 4,152,821 rows differ, every one only in the order of the words of one field |
| Streets | 87 of 89,473 differ in class (and the rank that follows), where two classes are equally frequent |
| Address streets and postcodes | 5,595 positions differ by 0.0000001 degrees |
| Index files | 17 of 27 byte for byte equal; the other 10 follow from the rows above and the order of houses within a street |

So nothing is missing or added, but "same bytes" does not hold, and it
would not hold between two runs of the old fetch either: these stages
depend on the order in which DuckDB reads rows (a list of words built with
`string_agg`, `mode` with ties, an average of floats, an `ORDER BY` with
equal keys). Making them repeatable is four small changes to the stage
scripts; I have not made them, because they change rows of an index whose
sets I cannot rerun at world size here.

Two faults the test found, both fixed: an empty first part lost the
geometry type and with it the address export (empty parts are no longer
kept), and the build's options were passed after the paths, where the tool
does not read them.
