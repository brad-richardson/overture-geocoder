#!/usr/bin/env bash
# Stamp a file of prototype index rows with their containing divisions.
#
#   scripts/proto_stamp_all.sh <divisions-release> <input.tsv> <output.tsv> [--merge-streets]
#
# Splits the input into 1M-row shards and runs proto_stamp_divisions.py once
# per shard, each in its own process (see that script for why), then joins
# the shards back up. PYTHON selects the interpreter; STAMP_LOCAL_ROOT the
# folder the release's divisions are under (default: the script's own), and
# STAMP_ARGS is handed to every run (for example "--memory-limit 6GB").
set -euo pipefail
release=$1 input=$2 output=$3 merge=${4:-}
python=${PYTHON:-python3}
here=$(cd "$(dirname "$0")" && pwd)
cache=$(dirname "$output")/stamp-cache
work=$cache/$(basename "$output").work
mkdir -p "$cache" "$work"
if [ ! -f "$cache/division.parquet" ]; then
  "$python" "$here/proto_stamp_divisions.py" --cache "$cache" --release "$release" --prepare \
      ${STAMP_LOCAL_ROOT:+--local-root "$STAMP_LOCAL_ROOT"} ${STAMP_ARGS:-}
fi
# Resumable: an interrupted run keeps its work directory, and a rerun only
# stamps the shards that have no output yet.
if [ ! -f "$work/split.done" ]; then
  split -l 1000000 -d -a 4 "$input" "$work/in."
  touch "$work/split.done"
fi
for shard in "$work"/in.*; do
  [ -e "$shard" ] || continue
  out=${shard/in./out.}
  # A dense shard can still exhaust memory; halve it and try again.
  if ! "$python" "$here/proto_stamp_divisions.py" --cache "$cache" --shard "$shard" \
         --output "$out.tmp" ${STAMP_ARGS:-}; then
    split -n l/2 -d -a 1 "$shard" "$shard.half."
    for half in "$shard".half.?; do
      "$python" "$here/proto_stamp_divisions.py" --cache "$cache" --shard "$half" \
          --output "$half.out" --threads 8 ${STAMP_ARGS:-}
    done
    cat "$shard".half.?.out > "$out.tmp"
    rm -f "${shard:?}".half.?.out "${shard:?}".half.?
  fi
  mv "$out.tmp" "$out"
  rm -f "${shard:?}"
done
cat "$work"/out.* > "$work/all"
rm -f "${work:?}"/out.*
"$python" "$here/proto_stamp_divisions.py" --cache "$cache" --finish "$work/all" \
    --output "$output" $merge ${STAMP_ARGS:-}
rm -rf "${work:?}"
