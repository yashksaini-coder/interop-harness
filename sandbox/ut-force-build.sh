#!/usr/bin/env bash
# Rebuild a list of transport images the way unified-testing's run.sh does with
# --force-image-rebuild (its PR workflow default), but without running tests, so
# the build cost alone can be timed. Usage: ut-force-build.sh <unified-repo> "id1|id2|..."
set -euo pipefail
REPO="$1"; FILTER="$2"
cd "$REPO/transport"
export TEST_ROOT="$PWD"
export SCRIPT_DIR="$PWD/lib"
export SCRIPT_LIB_DIR="$REPO/lib"
export CACHE_DIR="${CACHE_DIR:-/srv/cache}"
source "$SCRIPT_LIB_DIR/lib-common-init.sh"
init_common_variables
export TEST_TYPE=transport
for l in lib-github-snapshots lib-image-building lib-image-naming lib-output-formatting; do
  source "$SCRIPT_LIB_DIR/$l.sh"
done
mkdir -p "$CACHE_DIR/build-yamls"
build_images_from_section "implementations" "$FILTER" "${FORCE:-true}"
