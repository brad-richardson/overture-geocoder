#!/usr/bin/env bash
# PROTOTYPE: build a regional or world index, from the public Overture release to a
# finished index, with nothing that exists only on one machine.
#
#   scripts/proto_build_from_release.sh <release> --world <new-work-dir>
#   scripts/proto_build_from_release.sh <release> <xmin> <ymin> <xmax> <ymax> <work-dir>
#
# The index is <work-dir>/index. PYTHON selects the interpreter (needs
# duckdb), BIN the directory of the release binaries, THREADS and MEMORY the
# box limits handed to DuckDB, PROTO_BUILD_ARGS options for proto-build,
# DROP_FETCHED=1 drops each part of the release once it is read. Each
# stage prints its time and peak memory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
python=${PYTHON:-python3}
# The legacy staged build (--build-only) cannot emit suggestion pages.
split=${SPLIT_SEARCH:-${AFTER_BUILD:-1}}
if [[ $# == 3 && $2 == --world ]]; then
  work=$(realpath -m "$3")
  if [[ -e $work || ! -d $(dirname "$work") ]]; then
    echo "world build needs a new directory under an existing parent" >&2
    exit 2
  fi
  python=$(command -v "$python")
  python=$(realpath -s "$python")
  cd "$here/.."
  zstd --version
  for tool in proto-numbers proto-join proto-build proto-names geocoder-local; do
    test -x "crates/target/release/$tool" || { echo "missing release binary $tool" >&2; exit 1; }
  done
  profile=integrated
  if [[ $split == 1 ]]; then
    profile=integrated-split
    test -x crates/target/release/proto-reverse
  else
    if [[ ${WITH_SUGGEST:-0} == 1 ]]; then test -x crates/target/release/proto-suggest; fi
    if [[ ${WITH_REVERSE:-0} == 1 ]]; then test -x crates/target/release/proto-reverse; fi
  fi
  "$python" -c 'import duckdb, requests; duckdb.execute("INSTALL spatial; LOAD spatial")'

  for step in fetch numbers divisions streets join base buildings places index check; do
    "$python" -u scripts/proto_world_trial.py "$1" "$profile" "$work" "$step"
  done
  exit 0
fi
if [[ $# != 6 ]]; then
  echo "usage: $0 RELEASE (XMIN YMIN XMAX YMAX | --world) WORK_DIR" >&2
  exit 2
fi
release=$1 xmin=$2 ymin=$3 xmax=$4 ymax=$5 work=$6
bin=${BIN:-$here/../crates/target/release}
threads=${THREADS:-4} memory=${MEMORY:-6GB}
src=$work/release
mkdir -p "$work"
stage() {
  local name=$1; shift
  echo "== $name"
  /usr/bin/time -f "STAGE $name: %e s, peak memory %M KB" "$@"
  echo "   disk used by the work folder: $(du -sm "$work" | cut -f1) MB"
}
# Each part of the release is fetched just before the stage that reads it
# and, with DROP_FETCHED=1, dropped as soon as that stage is done: the disk
# then never holds more of the release than one theme's needed columns.
fetch() {
  local name=$1; shift
  local only=()
  for part in "$@"; do only+=(--only "$part"); done
  if [ ! -f "$src/fetched.$name" ]; then
    stage "fetch-$name" "$python" "$here/proto_fetch_area.py" --release "$release" \
        --bbox "$xmin" "$ymin" "$xmax" "$ymax" --out "$src" --memory-limit "$memory" \
        --threads "$threads" "${only[@]}"
    touch "$src/fetched.$name"
  fi
}
drop() {
  [ "${DROP_FETCHED:-0}" = 1 ] || return 0
  local name=$1; shift
  for part in "$@"; do
    rm -rf "${src:?}/${release:?}/${part:?}"
  done
  # A run started again fetches the part again.
  rm -f "${src:?}/fetched.${name:?}"
  echo "   dropped: $*; disk used by the work folder: $(du -sm "$work" | cut -f1) MB"
}
mkdir -p "$src"
fetch places theme=places/type=place
stage places "$python" "$here/proto_project_places.py" --release "$release" --local-root "$src" \
    --output "$work/places.tsv" --memory-limit "$memory" --threads "$threads"
drop places theme=places/type=place
# The divisions stay until the stamping below has made its own copy.
fetch divisions theme=divisions/type=division theme=divisions/type=division_area
region=()
if [[ $split == 1 ]]; then region=(--bbox "$xmin" "$ymin" "$xmax" "$ymax"); fi
stage divisions "$python" "$here/proto_project_divisions.py" --release "$release" --local-root "$src" \
    --output "$work/divisions.tsv" "${region[@]}" --memory-limit "$memory" --threads "$threads"
fetch segments theme=transportation/type=segment
stage streets "$python" "$here/proto_project_streets.py" --release "$release" --local-root "$src" \
    --output "$work/streets.tsv" --memory-limit "$memory" --threads "$threads"
drop segments theme=transportation/type=segment
fetch buildings named-buildings
stage buildings "$python" "$here/proto_project_buildings.py" --release "$release" --extract-root "$src" \
    --output "$work/buildings.tsv"
aliases=() extents=() options=()
if [[ $split == 1 ]]; then
  aliases=(--postal-aliases)
  extents=(--block-extents)
  options=(--split-search)
fi
if [[ ${SNAPPY_RECORDS:-$split} == 1 ]]; then options+=(--snappy-records); fi
fetch addresses theme=addresses/type=address
stage addresses "$python" "$here/proto_export_addresses.py" "${aliases[@]}" \
    --source "$src/$release/theme=addresses/type=address/*.parquet" \
    --output "$work/addresses.sorted.tsv" --temp "$work/duck-tmp" --memory "$memory" --threads "$threads"
drop addresses theme=addresses/type=address
stage numbers "$bin/proto-numbers" "${extents[@]}" "$work/addresses.sorted.tsv" "$work/address-streets.tsv" \
    "$work/numbers.bin" "$work/postcodes.tsv" "$work/street-postcodes.tsv" "$(wc -l < "$work/addresses.sorted.tsv")"
export PYTHON=$python STAMP_ARGS="--memory-limit $memory --threads $threads"
export STAMP_LOCAL_ROOT=$src
mkdir -p "$work/stamped"
stage stamp-places "$here/proto_stamp_all.sh" "$release" "$work/places.tsv" "$work/stamped/places.tsv"
# The first stamping has read the divisions into its cache.
drop divisions theme=divisions/type=division theme=divisions/type=division_area
stage stamp-streets "$here/proto_stamp_all.sh" "$release" "$work/streets.tsv" "$work/stamped/streets.tsv" --merge-streets
stage stamp-buildings "$here/proto_stamp_all.sh" "$release" "$work/buildings.tsv" "$work/stamped/buildings.tsv"
stage stamp-address-streets "$here/proto_stamp_all.sh" "$release" "$work/address-streets.tsv" "$work/stamped/address-streets.tsv"
base=()
if [[ $split == 1 ]]; then
  stage fetch-base "$python" "$here/proto_fetch_base.py" --release "$release" --output-dir "$src/$release/base" \
      --box="$xmin,$ymin,$xmax,$ymax" --memory-limit "$memory" --threads "$threads"
  stage base "$python" "$here/proto_project_base.py" --base-dir "$src/$release/base" --output "$work/base.tsv" \
      --memory-limit "$memory" --threads "$threads" "${region[@]}"
  drop base base
  if [[ -s $work/base.tsv ]]; then
    stage stamp-base "$here/proto_stamp_all.sh" "$release" "$work/base.tsv" "$work/stamped/base.tsv"
    base=("$work/stamped/base.tsv")
  fi
fi
stage building-names "$python" "$here/proto_join_building_names.py" "$work/stamped/buildings.tsv" \
    "$work/stamped/places.tsv" "$work/stamped/places.named.tsv"
cat "$work/stamped/places.named.tsv" "$work/stamped/streets.tsv" "$work/stamped/buildings.tsv" \
    "${base[@]}" "$work/divisions.tsv" > "$work/rows.tsv"
test "$(wc -l < "$work/stamped/address-streets.tsv")" -eq "$(wc -l < "$work/address-streets.tsv")"
stage join "$bin/proto-join" --stamped "$work/rows.tsv" "$work/stamped/address-streets.tsv" "$work/street-postcodes.tsv" \
    "$work/postcodes.tsv" "$work/rows-v9.tsv"
expected=$(cat "$work/rows.tsv" "$work/address-streets.tsv" "$work/postcodes.tsv" | wc -l)
test "$(wc -l < "$work/rows-v9.tsv")" -eq "$expected"
# PROTO_BUILD_ARGS: options for the build, e.g. "--drop-input" (the rows are
# deleted as soon as they are read, to make room).
# shellcheck disable=SC2086
stage build "$bin/proto-build" ${PROTO_BUILD_ARGS:-} "${options[@]}" "$work/rows-v9.tsv" "$work/index"
"$python" -c 'import json,sys; sys.exit(json.load(open(sys.argv[1]))["records"] != int(sys.argv[2]))' "$work/index/meta.json" "$expected"
mv "$work/numbers.bin" "$work/index/numbers.bin"
# AFTER_BUILD=0: stop here; the steps that follow are then run as jobs of
# their own (scripts/proto_after_build_step.sh), with PROTO_BUILD_ARGS
# holding --build-only.
if [ "${AFTER_BUILD:-1}" = 1 ]; then
  stage names "$bin/proto-names" "$work/index"
  if [[ $split != 1 && ${WITH_SUGGEST:-0} == 1 ]]; then stage suggest "$bin/proto-suggest" "$work/index"; fi
  stage reverse "$bin/proto-reverse" "$work/index"
fi
echo "== index"
du -sm "$work/index" | cut -f1 | xargs -I{} echo "index: {} MB"
ls -la "$work/index"
