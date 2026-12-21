#!/usr/bin/env bash
# Turn a finished local planet Places build into a directory the native
# evaluation server (crates/geocoder-local) can serve.
#
# run_local_planet_construction_v1.py stops after the head phase. The Worker's
# query path reads a *promoted* family tree (routing.json + objects/), so this
# runs the two remaining steps with filesystem targets only:
#
#   1. finalize  -> <work>/remote      (construction slice layout)
#   2. promote   -> <serve-root>/<slice-version>/families/places/
#
# Nothing here touches R2. The finalize tree is an intermediate copy and can
# be deleted once promotion has verified.
#
# usage: local_serving_tree.sh <work-dir> <overture-release> <slice-version> <serve-root>
#   e.g. local_serving_tree.sh /mnt/share/overture-local/planet-1216 \
#            2026-12-16.0 slice-2026-12-20.0 /mnt/share/overture-local/serve-root
set -euo pipefail

if [[ $# -ne 4 ]]; then
  sed -n '2,17p' "$0" >&2
  exit 2
fi
WORK=$(realpath "$1"); RELEASE=$2; VERSION=$3; SERVE=$(realpath "$4")
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PY=${PYTHON:-python3}
NS=construction-v1/local-planet-places

cd "$ROOT"
for required in contract.json plan.json head.json markers reductions staging; do
  [[ -e "$WORK/$required" ]] || { echo "missing $WORK/$required (is the head phase finished?)" >&2; exit 1; }
done

if [[ ! -f "$WORK/final.json" ]]; then
  echo "=== finalize -> $WORK/remote ($(date -u +%FT%TZ))"
  "$PY" scripts/construction_v1_hosted.py finalize \
    --contract "$WORK/contract.json" --store-root "$WORK/store-finalize" \
    --staging-root "$WORK/staging" --staging-report "$WORK/finalize-staging.json" \
    --family places --plan "$WORK/plan.json" --reductions-dir "$WORK/reductions" \
    --markers-dir "$WORK/markers" --head "$WORK/head.json" \
    --remote-root "$WORK/remote" --work-root "$WORK/final-work" \
    --output "$WORK/final.json"
fi

echo "=== promote -> $SERVE/$VERSION ($(date -u +%FT%TZ))"
"$PY" scripts/promote_construction_slice.py plan \
  --source "local:$WORK/remote" --slice-root "$NS/slice/slice-1/" \
  --markers-root "$NS/markers/" --family places \
  --reductions-dir "$WORK/reductions" --version "$VERSION" --release "$RELEASE" \
  --region-name planet --producer-commit "$(git rev-parse HEAD)" \
  --output "$WORK/promotion-plan.json"
"$PY" scripts/promote_construction_slice.py execute \
  --plan "$WORK/promotion-plan.json" --source "local:$WORK/remote" \
  --destination "local:$SERVE"

echo "=== done ($(date -u +%FT%TZ))"
echo "serve with: --places-routing $VERSION/families/places/routing.json"
