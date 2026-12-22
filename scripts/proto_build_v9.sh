#!/usr/bin/env bash
# PROTOTYPE: build index v9 in one step from the rows of an existing index
# and the sorted addresses of the same Overture release.
#
#   scripts/proto_build_v9.sh <rows.tsv> <addresses.sorted.tsv> <work-dir> <index-dir>
#
# <rows.tsv>               every stamped row the older index was built from
#                          (for v8: all-v8-<release>.tsv)
# <addresses.sorted.tsv>   from scripts/proto_export_addresses.py
#
# Nothing is stamped again: an address street takes its town, region and
# divisions from its row in <rows.tsv>. BIN names the directory of the
# release binaries (cargo build --release -p geocoder-proto).
set -euo pipefail
rows=$1 addresses=$2 work=$3 index=$4
bin=${BIN:-$(cd "$(dirname "$0")/.." && pwd)/crates/target/release}
mkdir -p "$work"
"$bin/proto-numbers" "$addresses" "$work/streets.tsv" "$work/numbers.bin" \
    "$work/postcodes.tsv" "$work/street-postcodes.tsv"
"$bin/proto-join" "$rows" "$work/streets.tsv" "$work/street-postcodes.tsv" \
    "$work/postcodes.tsv" "$work/rows-v9.tsv"
"$bin/proto-build" "$work/rows-v9.tsv" "$index"
mv "$work/numbers.bin" "$index/numbers.bin"
"$bin/proto-names" "$index"
"$bin/proto-pointers" "$index"
