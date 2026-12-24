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

- **The world**, for two reasons that remain. (1) The build's two large
  files stay on the build job's disk until the upload: about 101 GB at once
  against 86 GB free, until the upload while building is real (above).
  (2) Nothing of the world has run on a runner: the fetch's time from there,
  and the build's on 4 cores, are unknown. The address export is no longer
  one of the reasons (next section).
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

## The address export sorts in runs (`scripts/proto_export_addresses.py`)

It sorted 430 million rows in one statement: 23.8 GB of memory and 66 GB of
spill on this machine. Now the rows of one country, or of a range of regions
of a large country, are sorted and appended, in the order of the key; a run
holds at most `--run-rows` rows (40 million). The key's first two parts are
the country and the region, so runs in that order, each sorted by the rest,
are the whole file in order.

Proof that the output is the same (a sample of 4 of the 32 July address
files, 50,465,936 rows):

| | rows | memory at most | spill at most | output |
|---|---|---|---|---|
| one sort (24 GB limit) | 50,465,936 | 14.7 GB | none | reference |
| 24 runs of at most 3 million (6 GB limit) | 50,465,936 | 2.6 GB | none | same bytes |
| 11 runs of at most 40 million (2 GB limit, so that it must spill) | 50,465,936 | 2.8 GB | 0.9 GB | same bytes |

World size, from the July files: 430,832,352 rows in 43 runs, the largest
39,687,379 (United States, Alaska to Georgia). No single country and region
is over the limit; the largest is France, which has no region level, with
26,055,686. That largest run alone, measured from the full July files with
an 8 GB limit and 4 threads: 58.5 s, 9.2 GB of memory at most, 1.1 GB of
spill, a 4.1 GB run file. So at world size by estimate: under 12 GiB of
memory, a few GB of spill (not 20), and one run file of about 4 GB beside
the output. All 43 runs have not been run in one go: that is part of the
next world build.

A country whose one region held more than the limit would still be sorted as
one run: the script does not cut inside a region. None does today.

## First run (2026-12-24)

Started by hand from main by the coordinating session on Brad's word, with
the default box (4.2 51.8 5.4 52.6) and the switch off: run 51663826190,
20:43 to 20:57 UTC, 13 minutes. Preflight, build, the five after-build
steps and checks passed; the switch job was skipped. As the coordinator
reported: 9 of 9 trial checks right, reverse gave 1 answer, v1's `/health`
unchanged. The candidate is `candidates/2026-11-18.0.51663826190/` in
`geocoder-v2-proto`. My estimate before the run was 30 to 40 minutes.

Still not run: the switch job, any other box, the world.

## After-build steps on the world index, under a 12 GiB limit (2026-12-24)

Each step ran on world index v10 in a folder that links only the files the
step reads, in a memory group limited to 12 GiB with no swap. None was
stopped by the limit. `tables` was left out: v10's two tables are already
in the compact form.

| Step | Time | Peak resident memory | Reads | Writes |
|---|---|---|---|---|
| accel | 26 s | 9.4 GB | 32.6 GB | 3.41 GB |
| names | 51 s | 12.4 GB | 28.4 GB | 0.05 GB |
| pointers | 23 s | 20.9 GB | 28.4 GB | 0.27 GB |
| reverse | 524 s | 23.3 GB | 42.0 GB | 5.21 GB |

The outputs of accel, names and pointers are byte for byte v10's files.
The world index itself was not changed.

Peak resident memory for pointers and reverse is above the limit. That is
possible because the steps map their input files: pages of a file already
in the machine's cache are counted in the resident figure but not charged
to the limited group. So a second pass sampled each step's own memory
(what it holds apart from mapped files) twice a second:

| Step | Own memory, peak | Mapped file pages, peak |
|---|---|---|
| accel | 5 MB | 10.0 GB |
| names | 59 MB | 15.6 GB |
| pointers | under 1 MB | 26.0 GB |
| reverse | 410 MB | 17.3 GB |

The steps hold almost nothing of their own; nearly all of their memory is
mapped input, which the system can give back and read again. So memory is
not what stops them on a 16 GB runner. **Not measured:** how long they
take there, where the files are not already in the cache and a runner's
disk is slower; and a peak shorter than half a second would be missed by
the sampling.

## World build with the tie rule (2026-12-24)

The index builder alone, on v10's rows (155,744,927 records), with the
rule that orders rows at the same point by their bytes: 1,295 s, peak
memory 27.2 GB, work files at most 45.6 GB. Counts and file sizes equal
v10's. Nine files differ in bytes from v10 (records, postings, the areas
and locality tables, pointers, skips, the inline dictionary), as expected
when rows at one point change order; the dictionary, the typo table and
the names file are byte for byte the same.

Seven sets against it, compared case by case with v10 (expectation written
first: equal, or within one case per set): 5,840 queries, no case lost or
gained, no rank changed, no failed answer.

Not run at world size: the stage scripts with their tie rules (projection,
stamping, the address export in 43 runs). Those need a build from the
release files.
