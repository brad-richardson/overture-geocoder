# The v9 index on GitHub Actions — 2026-12-23

PROTOTYPE. Until today the v2 index had only been built on one machine, in
part from files that exist only there. This note says what the build needs
from the public Overture release onward, records a real run of a small area
on a standard hosted runner, and says what the whole world would take.

## 1. A real run on a standard runner

Workflow `.github/workflows/v2-trial-build.yml` (this branch only; no
secrets, no R2, no artifact, nothing uploaded; v1's workflows untouched).
Run 51211217863, `ubuntu-latest`: 4 cores, 15 GiB memory, 86 GB free disk.
Box 4.2 51.8 5.4 52.6 (Amsterdam, Rotterdam, The Hague, Utrecht), release
2026-12-16.0, DuckDB limited to 6 GB and 4 threads. Whole job 5 min 36 s.

| stage | what it does | runner s | peak memory | same on this machine |
|---|---|---|---|---|
| tools | cargo build, release | 15 | 0.3 GB | |
| fetch | box of places, addresses, segments, division areas; all divisions; named buildings, from public S3 | 42 | 3.5 GB | 291 s |
| places | project and rank places | 2 | 0.3 GB | 4 s |
| divisions | project all divisions (world) | 183 | 6.5 GB | 110 s |
| streets, buildings | project | 0.4 | 0.2 GB | 0.6 s |
| addresses | export sorted address rows | 5 | 1.8 GB | 2 s |
| numbers | house-number blocks | 3 | 0.1 GB | 3 s |
| stamp (4 kinds) | division chain on every row | 12 | 1.4 GB | 24 s |
| join | address streets, roads, postcodes | 3 | 0.03 GB | 5 s |
| build | the index | 58 | 4.3 GB | 79 s |
| names, pointers | side files | 3 | 1.4 GB | 2 s |

Fetched: 547,051 places, 4,144,564 addresses, 853,473 segments, 1,467
division areas, 4,714,501 divisions, 15,798 named buildings (0.93 GB).
Index: 5,581,538 records, 3,894 MB. Unit tests 23 of 23; nine questions
with known answers (`scripts/proto_trial_checks.py`) 9 of 9, with the same
read counts as on this machine.

Three things the run found, all fixed on the branch:

- `scripts/places_type_prior_v1.py` was archived off `main` with the v2
  pause; the places projection imports it. Restored from history.
- The runner installs DuckDB 2, which refuses the old lambda arrow; two
  scripts used it. This machine's 1.5.1 never complained.
- The first workflow let a failed build pass its step (a pipe into `tee`).

## 2. What the build needs, from the release onward

Inputs that existed only on this machine until now: the stamped row files
(a product of the stamp stage, hours of work but reproducible), the
archived prior module (restored), and the 2026-07-22 address files: the
world v8 and v9 addresses come from that release, which Overture's bucket
no longer holds. A build from the public release takes that release's
addresses instead, as the trial run did. The world v8 rows also mix
releases (places, divisions, buildings 2026-12-16.0; streets 2026-11-18.0).

World figures, measured on this machine (16 threads unless said):

| stage | input | time | peak memory | disk |
|---|---|---|---|---|
| fetch places, divisions | S3 | not timed | small | 13 GB + 4.9 GB |
| fetch segments | S3 | not timed | small | 92 GB |
| fetch addresses | S3 | not timed | small | 21 GB |
| named buildings | S3, whole buildings theme scanned for names | 3,191 s | not recorded | 0.35 GB out |
| project places | 13 GB | 55 s | not recorded | 27 GB of rows in all |
| stamp places / streets / buildings / address streets | rows | 1,422 / 1,027 / 118 / 165 s over 50 / 14 / 9 / 18 shards | about 2 GB a shard | |
| export addresses | 21 GB | 1,912 s (8 threads, 20 GB limit) | 23.8 GB | 39.7 GB out, 66 GB of DuckDB spill |
| numbers | 430.8 M addresses | 446 s | 1.3 GB | 13.7 GB out |
| join | rows | 297 s | 4.0 GB | 28.2 GB out |
| build | 154.3 M records | 2,564 s | 39.0 GiB (41.9 GB) | 83.0 GB index |
| names, pointers | index | 63 s | maps the records file | |

## 3. The whole world on standard runners

A standard runner is 4 cores, 16 GB and about 86 GB of free disk, six hours
a job, and artifacts between jobs.

What fits today, as a matrix of jobs with artifacts between them: fetch and
project by theme; the stamp stage, which is already cut in shards of about
2 GB each; the address export if cut by country (one job holds 21 GB in, 40
GB out and the spill only if the spill is bounded, which it is not today).

What does not fit: the build stage. It holds the whole world's postings in
memory (39 GiB) and needs 28 GB of rows and 83 GB of index on one disk at
once, 111 GB against 86 GB free. The segments alone (92 GB) do not fit
either unless they are projected while being read, never stored.

So, plainly: **the world build needs a larger runner or this machine as it
is written.** The smallest thing that works without rewriting is a larger
hosted runner with at least 64 GB of memory and 300 GB of disk for one job
(export, numbers, join, build), fed by standard-runner jobs for the rest.
About two hours of that job. Larger runners are billed per minute also on
public repositories; the price was not looked up for this note.

To fit standard runners the build would have to change in two ways:

1. Build on disk, not in memory: write sorted runs of postings and merge
   them (the dictionary and typo file likewise). Memory falls to a few GB.
2. Never hold rows and index together: read rows from a stream (artifact
   or R2) and upload each finished index file before starting the next.
   That needs storage access in the job, which this trial did not have.

A split by region with a join afterwards is not the easy road it sounds:
the index is one dictionary over one postings file, record numbers are
global, and joining regional parts is the same merge as in point 1.

Not done: any of those changes; a world run on Actions; a timing of the
world fetch from a runner (the trial fetched 0.93 GB in 42 s).
