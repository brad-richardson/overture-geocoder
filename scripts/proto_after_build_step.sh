#!/usr/bin/env bash
# PROTOTYPE: one of the steps that follow `proto-build --build-only`, as a
# job of its own. Each step reads a few files of the index and writes a few;
# a job needs only those on its disk.
#
#   scripts/proto_after_build_step.sh inputs  <step>    # files the step reads
#   scripts/proto_after_build_step.sh outputs <step>    # files it writes
#   scripts/proto_after_build_step.sh run <step> <dir>  # run it on <dir>
#   scripts/proto_after_build_step.sh steps             # the steps, in order
#
# The steps run one after the other: all but `reverse` rewrite `meta.json`.
# BIN is the directory of the release binaries.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${BIN:-$here/../crates/target/release}
steps="accel names pointers reverse tables"
if [[ ${WITH_SUGGEST:-0} == 1 ]]; then steps+=" suggest"; fi
inputs() {
  case $1 in
    accel) echo "terms.dict postings.bin areas.bin meta.json" ;;
    names | pointers | suggest) echo "records.bin meta.json" ;;
    reverse) echo "records.bin numbers.bin meta.json" ;;
    tables) echo "cells.idx records.idx meta.json" ;;
    *) echo "unknown step: $1 (one of: $steps)" >&2; return 2 ;;
  esac
}
outputs() {
  case $1 in
    accel) echo "terms-inline.dict terms-inline.idx common.terms skips.bin areas.bloom meta.json" ;;
    suggest) echo "suggest.bin suggest.idx meta.json" ;;
    names) echo "names.bin names.idx meta.json" ;;
    pointers) echo "pointers.bin pointers.idx meta.json" ;;
    reverse) echo "reverse-blocks.bin reverse-blocks.idx reverse-points.bin reverse-points.idx" ;;
    tables) echo "cells.idx records.idx meta.json" ;;
    *) echo "unknown step: $1 (one of: $steps)" >&2; return 2 ;;
  esac
}
case ${1:-} in
  steps) echo "$steps" ;;
  inputs) inputs "${2:?step}" ;;
  outputs) outputs "${2:?step}" ;;
  run)
    step=${2:?step} dir=${3:?index directory}
    for file in $(inputs "$step"); do
      [ -f "$dir/$file" ] || { echo "error: $step needs $dir/$file" >&2; exit 1; }
    done
    case $step in
      tables) tool=("$bin/proto-tables" --mark-v9 "$dir") ;;
      accel) tool=("$bin/proto-accel" --lists-only "$dir") ;;
      *) tool=("$bin/proto-$step" "$dir") ;;
    esac
    /usr/bin/time -f "STAGE $step: %e s, peak memory %M KB" "${tool[@]}"
    for file in $(outputs "$step"); do
      [ -f "$dir/$file" ] || { echo "error: $step did not write $dir/$file" >&2; exit 1; }
    done
    ;;
  *) sed -n 2,12p "$0" >&2; exit 2 ;;
esac
