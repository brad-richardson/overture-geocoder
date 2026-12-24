#!/usr/bin/env bash
# PROTOTYPE: index v9 of one box, from the public Overture release to a
# finished index, with nothing that exists only on one machine.
#
#   scripts/proto_build_from_release.sh <release> <xmin> <ymin> <xmax> <ymax> <work-dir>
#
# The index is <work-dir>/index. PYTHON selects the interpreter (needs
# duckdb), BIN the directory of the release binaries, THREADS and MEMORY the
# limits handed to DuckDB, PROTO_BUILD_ARGS options for proto-build. Each
# stage prints its time and peak memory.
set -euo pipefail
release=$1 xmin=$2 ymin=$3 xmax=$4 ymax=$5 work=$6
here=$(cd "$(dirname "$0")" && pwd)
python=${PYTHON:-python3}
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
if [ ! -f "$src/fetched" ]; then
  stage fetch "$python" "$here/proto_fetch_area.py" --release "$release" \
      --bbox "$xmin" "$ymin" "$xmax" "$ymax" --out "$src" --memory-limit "$memory" --threads "$threads"
  touch "$src/fetched"
fi
stage places "$python" "$here/proto_project_places.py" --release "$release" --local-root "$src" \
    --output "$work/places.tsv" --memory-limit "$memory" --threads "$threads"
stage divisions "$python" "$here/proto_project_divisions.py" --release "$release" --local-root "$src" \
    --output "$work/divisions.tsv" --memory-limit "$memory" --threads "$threads"
stage streets "$python" "$here/proto_project_streets.py" --release "$release" --local-root "$src" \
    --output "$work/streets.tsv" --memory-limit "$memory" --threads "$threads"
stage buildings "$python" "$here/proto_project_buildings.py" --release "$release" --extract-root "$src" \
    --output "$work/buildings.tsv"
stage addresses "$python" "$here/proto_export_addresses.py" \
    --source "$src/$release/theme=addresses/type=address/*.parquet" \
    --output "$work/addresses.sorted.tsv" --temp "$work/duck-tmp" --memory "$memory" --threads "$threads"
stage numbers "$bin/proto-numbers" "$work/addresses.sorted.tsv" "$work/address-streets.tsv" \
    "$work/numbers.bin" "$work/postcodes.tsv" "$work/street-postcodes.tsv"
export PYTHON=$python STAMP_ARGS="--memory-limit $memory --threads $threads"
export STAMP_LOCAL_ROOT=$src
mkdir -p "$work/stamped"
stage stamp-places "$here/proto_stamp_all.sh" "$release" "$work/places.tsv" "$work/stamped/places.tsv"
stage stamp-streets "$here/proto_stamp_all.sh" "$release" "$work/streets.tsv" "$work/stamped/streets.tsv" --merge-streets
stage stamp-buildings "$here/proto_stamp_all.sh" "$release" "$work/buildings.tsv" "$work/stamped/buildings.tsv"
stage stamp-address-streets "$here/proto_stamp_all.sh" "$release" "$work/address-streets.tsv" "$work/stamped/address-streets.tsv"
stage building-names "$python" "$here/proto_join_building_names.py" "$work/stamped/buildings.tsv" \
    "$work/stamped/places.tsv" "$work/stamped/places.named.tsv"
cat "$work/stamped/places.named.tsv" "$work/stamped/streets.tsv" "$work/stamped/buildings.tsv" \
    "$work/stamped/address-streets.tsv" "$work/divisions.tsv" > "$work/rows.tsv"
stage join "$bin/proto-join" "$work/rows.tsv" "$work/address-streets.tsv" "$work/street-postcodes.tsv" \
    "$work/postcodes.tsv" "$work/rows-v9.tsv"
# PROTO_BUILD_ARGS: options for the build, e.g. "--drop-input" (the rows are
# deleted as soon as they are read, to make room).
# shellcheck disable=SC2086
stage build "$bin/proto-build" "$work/rows-v9.tsv" "$work/index" ${PROTO_BUILD_ARGS:-}
mv "$work/numbers.bin" "$work/index/numbers.bin"
stage names "$bin/proto-names" "$work/index"
stage pointers "$bin/proto-pointers" "$work/index"
stage reverse "$bin/proto-reverse" "$work/index"
echo "== index"
du -sm "$work/index" | cut -f1 | xargs -I{} echo "index: {} MB"
ls -la "$work/index"
