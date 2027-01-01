# Sizing: reverse, id lookup, and the build on hosted runners

Date: 2026-12-24. Status: **sizing only; nothing here is built.** Figures
marked "estimate" are arithmetic from the index's own numbers, not
measurements. Each part ends with what has to be measured before work starts.

Index figures used (world v10, `meta.json` and file sizes): 155,744,927
records in `records.bin` (28.4 GB, 182 bytes a record on average, blocks of
64 records); 430.8 million address points in `numbers.bin` (13.7 GB), one
block per address street; 1,544,177 occupied cells.

## 1. Reverse to addresses, streets and places

### What the index already gives

- Records are written in the order of a 24-bit Morton code of their position
  (`build.rs`: `order.sort_unstable()` on `morton(lat, lon)`), one step being
  about 2.4 m at the equator. Neighbours on the ground are, mostly,
  neighbours in the file. `cells.idx` says where each coarse cell (12 bits an
  axis, about 10 km) begins.
- Each record carries its locality, region and country, so a reverse answer
  has its division names without a second lookup.
- So reverse needs no new world build and no second index for records.

### What is missing

1. **Where in the file a fine position is.** A coarse cell holds 100 records
   on average but a dense one far more, and finding the right blocks inside
   it by bisection would cost a read a step. A side file with the Morton code
   of each block's first record fixes that: 2.43 million blocks × 8 bytes =
   19.5 MB (estimate), less once packed. It is made by one pass over
   `records.bin`, as the names and pointers files are.
2. **Address points.** The 430.8 million addresses are not records; they sit
   in their street's block, and the street's record has one position for the
   whole street in its locality. A long street's record can lie far from the
   house asked for. Two ways:
   - (a) a side file of address points in Morton order, each pointing at its
     street's record and its row in the block: 430.8 million × about 12 bytes
     = about 5.2 GB (estimate), about $0.08 a month more. One or two more
     reads a query. Made from `numbers.bin` and the records, again without a
     world build.
   - (b) find the nearest address streets by their record position and read
     their blocks. No new file, but wrong wherever the street is long.
   I expect (a) to be needed; the measurement below decides.
3. **Nothing nearby** (sea, wilderness): v2 has no division shapes. Such a
   point answers empty, or is passed to v1's `/reverse` as the prototype
   already passes `/v1/` requests. No change to v1.

### A query, as estimated

The point's Morton code and its eight neighbouring fine cells give a handful
of ranges in the file (neighbours on the ground are not always neighbours in
Morton order, hence several). Estimate: 4 to 12 range reads of one or two
blocks each, in one round, plus one or two for the address file; the answer
is the nearest by true distance within `radius`. That is the same order as a
forward query (11 reads for "Rijksmuseum Amsterdam" live).

### What holds from the design of 2026-07-25

Holds: nearest neighbour over points within a bounded radius for places and
addresses; containment for divisions; one design for both families; the
dense-cell problem. Does not apply: the positions artifact, the
`cell\0token` and `route_hash` keys, packs and directories. Those belonged to
the construction-v1 layout; today's one index is already in spatial order.

### To measure before building

Written down before the run, with expected numbers: for a seeded sample of
address points, place points and random land points in the trial area and in
two dense cities, the true nearest record by brute force against what the
range scan finds, with reads counted. Pass marks proposed: the true nearest
found in at least 99% of cases within 250 m; at most 16 reads at the 95th
percentile; way (b) kept only if it finds the right address in at least 95%.

### Work, in order

1. The measurement (offline, on the indexes on disk).
2. The block-code file and, if needed, the address-point file, as side-file
   tools; the reverse search in `geocoder-proto`; the route in the local
   server; a reverse test set drawn by a seeded rule.
3. Upload of the side files beside v10 and a deploy of the prototype: both
   need Brad's word.

## 2. Id lookup

Brad's decision: the same index as v1, a compatible shape, only what is
available today filled in.

- **v1's id index** (read from `stac/id_index.rs` and the README): Parquet
  shards by id prefix under the serving version in v1's bucket, read by range
  requests; each answer has the id's box and, in format 3, type, theme,
  source file, last release seen, and the Overture path. Built monthly by
  `rebuild-r2-shards.yml`. I did not count its ids; the 4.3 billion is the
  coordinating session's figure. Its size is about 120 GB by the pipeline
  note of 2026-07-02.
- **For an id outside v2's index** the answer can hold: id, box, type, theme,
  release, Overture path, and whether it exists in the current release. Not
  name or address.
- **Two ways for v2 to read it:**
  - (a) ask v1's public `/id/` route, as the prototype's `/v1/id/` already
    does. No new code in v2 beyond reshaping; costs v1 a request each.
  - (b) bind v1's bucket to the v2 Worker read-only and carry v1's reader
    over (its Parquet reader already compiles for the Worker). No load on
    v1's Worker, but v2 then depends on v1's file layout and holds a binding
    to v1's bucket.
  Recommendation: (a) first; (b) only if the load on v1 shows.
- **For an id v2 indexes** the full feature needs the record. With the box
  from v1's index and the reverse files of part 1, the record is found by
  position: read the blocks at the box's centre and match the id. No id file
  of v2's own. Address ids are found the same way through the address-point
  file. To be confirmed by the reverse measurement (the id must be among the
  records read in at least 99%).
- **All attributes for any id** would mean reading Overture's own files,
  which are zstd-compressed, and zstd does not compile for the Worker. Not
  sized further, as decided.

## 3. The world build on hosted runners

Brad: no local machine in the chain. A standard hosted runner had 4 cores,
15 GiB of memory and 86 GB of free disk in the trial run, six hours a job.

### What does not fit today (from the note of 2026-12-23, and v10)

| Stage | Needs | Runner has |
|---|---|---|
| Build | 43.0 GiB of memory (v10) | 15 GiB |
| Build | 28 GB of rows and 83.6 GB of index on one disk | 86 GB |
| Address export | 23.8 GB of memory, 66 GB of spill | 15 GiB, 86 GB |
| Segments | 92 GB stored before projecting | 86 GB |
| Named buildings | whole buildings theme scanned, 3,191 s on 16 threads here | 4 cores, unmeasured |
| Addresses | world v8 to v10 use the 2026-07-22 files on this machine | must come from the public release |

### Required changes

1. **Build on disk.** Postings (1.11 billion, 31.3 GB), the dictionary (36.2
   million terms) and the typo file (160.8 million rows) written as sorted
   runs and merged. The per-record tables the build keeps in memory need a
   profile first: 155.7 million records × even 40 bytes is 6 GB.
2. **Never rows and index on one disk.** Rows arrive as a stream and each
   finished index file is uploaded and removed before the next. That needs
   storage the jobs can reach: a staging prefix in the prototype bucket, with
   R2 credentials as Actions secrets. Artifacts are not meant for tens of GB.
3. **Address export by country**, as a matrix of jobs, so spill is bounded.
4. **Segments projected while read**, never stored whole.
5. **Named buildings by source file**, as a matrix.
6. **Addresses from the public release.** The sets must be run on such an
   index before it serves: the addresses differ from July's.
7. **Upload, switch and lookup-object load in the workflow**, with v1's
   pattern: verify against the sets, upload beside the serving index, switch,
   keep one predecessor.

### How to know the new build is right

The on-disk build must write the same bytes as today's in-memory build from
the same rows: compared file by file on the trial area, then on world v10's
rows. Equal files mean no accuracy question at all. Only then the address
change (6), measured separately on all sets.

### Unknown until measured

- Memory by structure in the build (the profile).
- Time on 4 cores: the build took 2,606 s here on 10 threads; a merge on 4
  cores may take two to three times that. Under six hours by estimate only.
- The world fetch from a runner (the trial fetched 0.93 GB in 42 s).
- The cost of staging in R2: about 70 GB for some hours a month is cents in
  storage; the write operations were not counted.

### Fallback: a larger runner

Looked up 2026-12-24, and the sources disagree. GitHub's current billing page
lists a Linux 16-core runner at $0.064 a minute; older pages and a third-party
post say $0.042. A two-hour job would be about $5 to $8 a build. Larger
runners are offered to organisations on the Team or Enterprise plans; this
repository is under a personal account, so it would have to move to an
organisation first. I did not confirm the 16-core runner's memory (64 GB by
the usual scaling). To be checked on the live pricing page before relying on
it.

### Decisions for Brad in this part

| # | Question | Recommendation |
|---|---|---|
| 1 | R2 credentials for the prototype bucket as Actions secrets, for staging and upload? | Yes, a token scoped to that bucket only. |
| 2 | May the workflow switch the prototype by itself after the sets pass, or stop for a yes? | Stop for a yes until two monthly builds have gone well. |
| 3 | Larger runner as fallback, which means an organisation and a paid plan? | Only if the profile shows the on-disk build cannot fit 15 GiB. |

## 4. Measured on 2026-12-24

### Reverse (rule, pass marks and expected numbers written before the run)

Seed `v2-reverse-2026-12-24`. Records and address points of four areas taken
from world v10 in file order, so block numbers are the world's: the
Netherlands box (4.10 million records, 16.77 million address points), New
York City (0.73 / 1.44 million), Tokyo (0.75 / 0.38 million), São Paulo (0.96
/ 5.19 million). The records are in Morton order in all four (checked).

The scan simulated: the query point's cell at level 18 of the Morton code
(about 150 m) and its 8 neighbours; each run of whole 64-record blocks is one
read. If the nearest record found is farther than the edge of that square, a
second round at level 16, then a third at level 14. 1,000 queries per area
and kind: A, an address point moved 5 to 30 m; P, a place moved 5 to 30 m; R,
a random point with a record within 5 km. Brute force over the area agreed
with every answer the scan called certain (0 of 200 differ per row for A and
P).

Nearest record of the layers place, building, street, address street:

| Area | Kind | Certain in round 1 | Within 2 rounds | Reads p50 / p95 / max | KB read, p95 |
|---|---|---|---|---|---|
| Netherlands | A | 96.6% | 99.9% | 1 / 3 / 6 | 55 |
| Netherlands | P | 100% | 100% | 1 / 3 / 5 | 77 |
| Netherlands | R | 24.7% | 73.7% | 2 / 6 / 12 | 153 |
| New York | A | 95.5% | 100% | 2 / 4 / 7 | 121 |
| New York | P | 100% | 100% | 3 / 5 / 5 | 582 |
| New York | R | 66.9% | 90.3% | 2 / 7 / 11 | 340 |
| Tokyo | A | 97.1% | 100% | 2 / 4 / 8 | 126 |
| Tokyo | P | 100% | 100% | 2 / 4 / 5 | 289 |
| Tokyo | R | 82.8% | 92.2% | 2 / 5 / 9 | 163 |
| São Paulo | A | 99.9% | 100% | 2 / 4 / 5 | 67 |
| São Paulo | P | 100% | 100% | 2 / 4 / 5 | 190 |
| São Paulo | R | 89.4% | 99.5% | 2 / 4 / 10 | 123 |

The KB figures use the area's mean record size, so they are estimates; the
read and block counts are exact for the simulation.

The nearest address point, for the A queries:

| Area | Way (a), address file: certain within 2 rounds | Reads p50 / p95 / max | KB p95 | Way (b), three nearest address streets: right address |
|---|---|---|---|---|
| Netherlands | 100% | 1 / 2 / 4 | 48 | 66.7% |
| New York | 100% | 1 / 2 / 4 | 48 | 19.3% |
| Tokyo | 100% | 1 / 2 / 4 | 24 | 42.1% |
| São Paulo | 100% | 1 / 2 / 4 | 48 | 55.8% |

Against the marks:

1. True nearest record within two rounds in at least 99% of A and P: **met**
   in every area (99.9% to 100%).
2. Reads at most 16 at the 95th percentile: **met** (3 to 5). At most 256 KB:
   met for A everywhere; **not met for P in New York (582 KB) and Tokyo (289
   KB)**. A 150 m square in a dense centre holds many records. The first
   round should start one or two levels finer there; not yet measured.
3. Way (b) at least 95%: **not met** (19% to 67%; I expected 85%). The
   address-point file, way (a), is needed.
4. Way (a) at most 4 reads at the 95th percentile: **met** (2).
5. Id by position, below: met for the ids v1 knows.

Random points: within three rounds (about 2.4 km) 93.1% to 100% are certain;
the rest have no record that near and would answer empty or go to v1's
division reverse.

A street's record is one point for the whole street, so "nearest street" by
this scan is the nearest street point on record, not the nearest street
line. Not measured here.

### Id by position

50 ids per kind from the Netherlands box, asked of v1's public `/id/` (250
requests, paced); then the level-18 scan at the centre of the box v1 gives.

| Kind | Known to v1 | Record among the blocks read, round 1 | Box diagonal, p50 / p95 |
|---|---|---|---|
| Place | 46 of 50 | 46 of 46 | 1 m / 1 m |
| Building | 50 of 50 | 50 of 50 | 48 m / 106 m |
| Street | 50 of 50 | 50 of 50 | 149 m / 588 m |
| Division | 50 of 50 | 50 of 50 | 1 m / 1 m |
| Address | 10 of 50 | 10 of 10 | 1 m / 1 m |

So v2 needs no id file of its own: an id v1 knows leads to v2's record in
one round. But **v1's id index and v2's index come from different Overture
releases** (v1: 2026-11-18.0; v2: places 2026-12-16.0, addresses
2026-07-22). v1 does not know 40 of 50 sampled address ids and 4 of 50 place
ids. With both built from the same release each month, as the hosted build
would do, this gap closes; until then `/v2/id/` answers 404 for such ids
although search returns them.

### Build memory

Trial area (9.92 million records, 54.5 million postings), sampled every
second from `/proc/<pid>/status`, load average about 20:

| | Whole process | Of which the build's own memory | Of which mapped file pages |
|---|---|---|---|
| Peak of the whole | 2.55 GiB | 0.14 GiB | 2.41 GiB |
| Peak of its own memory | 1.37 GiB | 1.36 GiB | 0 |

The peak the build reports is mostly pages of mapped files (the rows it
reads and the scratch file it sorts in), which the system can drop. Its own
memory has two humps: 1.08 GiB at the end of tokenising and 1.36 GiB while
the typo rows are sorted.

Scaled to the world by structure (**estimate**; record order 16 bytes and
record table 32 bytes a record, record-term list 4 bytes a posting, the
dictionary, and the typo rows at 76 bytes each as measured): about 17 to 19
GiB at the end of tokenising and about 11 GiB in the typo sort, against the
43.0 GiB the world build reported. A world run with the same sampling would
confirm it; my permission check blocked that run and it waits for Brad.

What follows for a 15 GiB runner, if the estimate holds:

- Memory is over by a few GiB, not by a factor of three. Moving the
  per-record tables and the typo rows into scratch files, as the posting
  entries already are, would be enough; no full rewrite as sorted runs.
- Disk is the harder limit: rows 28 GB, the scratch file about 31 GB,
  postings 31 GB and records 28 GB are on disk together, about 118 GB
  against 86 GB free.
- Time on 4 cores is not known; the build is mostly one thread (2,606 s
  here), so it should not be far off.

## 5. The build from disk (2026-12-24, commit 1b29315)

Aim set by the coordinating session: own memory under 10 GiB and at most 60
GB of disk at once for the world, by estimate, shown on the trial area; the
same bytes as today's output, or each difference explained.

### What changed in `build.rs`

- What the build knows per record (the record order, the per-record table,
  each record's terms, the word-pair candidates, the two per-term side lists)
  goes to work files in record order as it is found, and is read back front
  to back.
- The posting entries are written as runs sorted by term and merged; the
  typo rows likewise. The mapped scratch file that the entries were
  scattered into is gone.
- Every finished file is written once, front to back, to a staging place
  behind a small interface. The staging place is a local folder; the object
  store behind the same interface is a stub that returns an error and uses
  no key.
- Options: `--work <dir>`, `--run-entries <n>`, `--drop-input` (delete the
  rows once the records are written; they are not read after that) and
  `--build-only` (leave the derived files to `proto-accel` and
  `proto-tables`, so that step can be a job of its own).

In memory stay the dictionary, the area rows, the locality clusters and one
run being sorted.

### Same bytes

Trial area, 9,919,347 records, 54,540,970 postings, against the output of
the build as it was this morning: 19 of 20 files are byte for byte the same,
with runs of 2, 4 and 32 million entries (28, 14 and 2 runs).

The one that differs is `locality.bin`, and the old build wrote it
differently from run to run: of 32,223 rows, 79 differ between two runs of
the old build. Where a locality has clusters of equal size, the old build
took them in hash-map order. The new build takes the smaller cell first, so
two builds agree. 73 rows differ from this morning's file, every one of them
a tie of that kind (same name, same count).

Unit tests 23 of 23; lint clean. The sets were not run again: the index is
the same but for those ties.

### Memory and time, trial area

| Run | Own memory, peak | Whole process, peak | Time |
|---|---|---|---|
| Old build | 1.36 GiB | 2.55 GiB | 246 s |
| New build, runs of 32 million | 1.67 GiB (one run and its sort) | | 138 s |
| New build, limited to 1 GiB, input not in the page cache | | 1.00 GiB | 137 s |
| New build, limited to 512 MiB, input not in the page cache | | 0.50 GiB | 198 s |

The limited runs used `systemd-run --user --scope -p MemoryMax=…` with swap
off and runs of 2 million entries, the input copied and pushed out of the
page cache first (0 of 437,788 pages cached), `--drop-input` and
`--build-only`; the eight files of the build proper came out the same.
Machine load 23 to 27 throughout, so the times are not clean.

A first limited run failed: it was stopped while the typo rows were sorted
in memory. That is why they are sorted in runs now.

By phase, own memory with runs of 32 million: ordering 0.15 GiB, tokenising
0.22, writing runs 1.67, merging 0.77.

### The world, by estimate

| | Estimate | From |
|---|---|---|
| Ordering the rows | 2.5 GiB | 16 bytes × 155.7 million |
| Tokenising | about 3 GiB | 81 bytes a term measured × 36.2 million, plus area rows |
| Writing runs | about 4.6 GiB | dictionary, plus one run of 32 million and its sort (1.5 GiB) |
| Merging | about 4.3 GiB | dictionary, one typo run, the longest list |
| **Own memory, peak** | **about 5 GiB** | aim: under 10 |
| Work files, tokenising | about 12 GB, beside 28.4 GB of rows | |
| Work files, merging | 40.8 GB | 32 bytes × (1,113.4 million entries + 160.8 million typo rows); the trial's 2.36 GB matches this sum exactly |
| **Disk at once, outputs staged away, input dropped** | **about 41 GB** | aim: at most 60 |
| Disk at once, outputs kept on the same disk | about 101 GB | plus records 28.4 GB and postings 31.3 GB |

So the disk aim is met only when the two large outputs really leave the
machine as they are written. The local-folder stand-in cannot show that; it
shows that nothing is read back. The derived files need the dictionary and
the postings again (32 GB), and the names and pointers need the records
(28 GB): each as a job of its own fits.

Not shown: the world itself. Time on a 4-core runner is unknown; the build
is one thread. On the trial area a limit of 1 GiB, which is to its 9.9
million records what 15.7 GiB is to the world's, cost nothing measurable;
512 MiB (7.9 GiB for the world) cost 44% in time.

### One Overture release (rule of the monthly build)

Both indexes that serve together, v1's id index and v2's index, are built
from the same Overture release, and every theme of v2's index from that one
release. The build writes the release of each input into a small manifest as
it fetches; the job that builds the index reads the manifest first and stops
if the releases differ, among v2's inputs or from the release v1's `/health`
reports. Today they differ (v1: 2026-11-18.0; v2: places, divisions and
buildings 2026-12-16.0, streets 2026-11-18.0, addresses 2026-07-22), which
is why v1 does not know 40 of 50 sampled address ids. The check is not
written yet; it belongs to the workflow.

## 6. A finer first round in dense places (2026-12-24)

Rule, written before the run with the marks unchanged: the block-code file
says, without reading a record, how many blocks the level-18 square spans.
If more than 8, the first round is at level 20 (about 38 m), then 18, then
16; otherwise 18, 16, 14 as before. Same seed, areas and queries.

| Area | Kind | Within 2 rounds | Reads p50 / p95 / max | KB read, p95, before | after |
|---|---|---|---|---|---|
| Netherlands | A | 99.9% | 1 / 3 / 6 | 55 | 55 |
| Netherlands | P | 100% | 1 / 3 / 4 | 77 | 66 |
| New York | A | 100% | 2 / 4 / 7 | 121 | 85 |
| New York | P | 100% | 2 / 4 / 5 | 582 | 97 |
| Tokyo | A | 100% | 1 / 4 / 8 | 126 | 88 |
| Tokyo | P | 100% | 1 / 4 / 4 | 289 | 89 |
| São Paulo | A | 100% | 2 / 4 / 5 | 67 | 67 |
| São Paulo | P | 100% | 2 / 4 / 6 | 190 | 90 |

Both marks are now met for address and place points in every area: certain
within two rounds in at least 99.9%, at most 4 reads and at most 97 KB at
the 95th percentile. I had expected the share within two rounds to fall to
about 98.5% for address points in New York and Tokyo; it did not fall.
Random points are as before (New York 315 KB at the 95th percentile, where
the square is sparse on one side and dense on the other; no mark was set
for them).

## 7. The reverse route against brute force (2026-12-24)

Trial index D with the reverse files (`proto-reverse`: 49 s; block table
2.5 MB, address points 438 MB for 36.5 million). Marks written before the
run; 1,200 points (400 near an address, 400 near a place, 400 random), each
asked four ways with limit 1, and 200 with limit 5.

| Mark | Result |
|---|---|
| First answer equals brute force's nearest, or both empty | 4,800 of 4,800 |
| Limit 5 equals brute force's five nearest | 200 of 200 |
| Reads, 95th percentile, default layers, at most 8 | **not met at addresses**: 9 (places 8, random 3) |
| An address answer has number, street and id | 798 of 798 |

Two things I had not expected. The first run returned a farther street for
8 street-only queries in New York: a round over a dense square is not read
past 128 blocks, and the route then answered from what it had. It now
answers only from the distance it has read whole and reports
`radius_searched` (14 queries of 4,800, all street-only). And the read
count is higher than section 6's because the route reads the block table
from storage (the measurement held it in memory) and an address answer
costs the street's record and its number block.
