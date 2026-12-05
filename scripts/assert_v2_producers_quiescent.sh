#!/usr/bin/env bash
# Fail unless every paused v2 producer workflow is unable to run and idle.
#
# Usage: scripts/assert_v2_producers_quiescent.sh "<error-message suffix>"
# Needs GH_TOKEN and GITHUB_REPOSITORY; run from the repository root.
#
# The v2 producer workflows were disabled on 2026-09-02 and their files were
# later removed from main (tag `v2-paused-2026-09` preserves them). Either
# state keeps them from starting: a disabled workflow cannot be dispatched,
# and `workflow_dispatch` only starts workflows that exist on the default
# branch. So a producer is accepted when:
#   - its file is still in this checkout and its state is disabled_manually; or
#   - its file is gone and GitHub reports it deleted or disabled_manually, or
#     no longer resolves it (404).
# Any other state, or any queued/in-progress run, fails closed.
set -euo pipefail

suffix="${1:-}"
workflow_dir=".github/workflows"

for workflow in \
  construction-v1.yml \
  reverse-v2.yml \
  promote-v2-release.yml \
  preview-v2-candidate.yml \
  build-places-region.yml \
  rehearse-address-r2-map-reduce.yml \
  release-slice-families.yml \
  usa-scale-signal.yml \
  hosted-rowgroup-data-spike.yml \
  reverse-address-probe.yml
do
  if [ -e "$workflow_dir/$workflow" ]; then
    state=$(gh api \
      "repos/$GITHUB_REPOSITORY/actions/workflows/$workflow" --jq .state)
    [ "$state" = disabled_manually ] || {
      echo "::error::A paused v2 producer is enabled${suffix}."
      exit 1
    }
  else
    if ! response=$(gh api \
      "repos/$GITHUB_REPOSITORY/actions/workflows/$workflow" --jq .state 2>&1); then
      case "$response" in
        *"HTTP 404"*) continue ;;
        *)
          echo "::error::Could not read a paused v2 producer's state${suffix}."
          exit 1
          ;;
      esac
    fi
    case "$response" in
      deleted | disabled_manually) ;;
      *)
        echo "::error::A removed v2 producer is not deleted or disabled${suffix}."
        exit 1
        ;;
    esac
  fi
  for run_state in queued in_progress waiting requested pending; do
    active=$(gh api --method GET \
      "repos/$GITHUB_REPOSITORY/actions/workflows/$workflow/runs" \
      -f status="$run_state" -f per_page=1 --jq .total_count)
    [ "$active" = 0 ] || {
      echo "::error::A paused v2 producer has an active run${suffix}."
      exit 1
    }
  done
done
