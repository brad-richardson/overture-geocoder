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
