#!/usr/bin/env bash
#VC: prepare a fresh machine: build shell, then nix with symbols, out of tree. About 8 minutes on 4 cores. Safe to re-run.
set -euo pipefail
HARNESS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export KLAW_WORK=${KLAW_WORK:-/home/user/klaw-work}
mkdir -p "$KLAW_WORK"
if [ ! -s "$KLAW_WORK/devenv.sh" ]; then
  nix print-dev-env -f "$HARNESS/shell.nix" --profile "$KLAW_WORK/devprofile" > "$KLAW_WORK/devenv.partial"
  mv "$KLAW_WORK/devenv.partial" "$KLAW_WORK/devenv.sh"
fi
if [ ! -e "$KLAW_WORK/build/build.ninja" ]; then
  "$HARNESS/kx" bash -c 'cd "$1/.." && meson setup "$KLAW_WORK/build" . $mesonFlags -Dbuildtype=release -Ddebug=true -Db_lto=false \
    -Dunit-tests=false -Dfunctional-tests=false -Djson-schema-checks=false -Ddoc-gen=false --prefix="$KLAW_WORK/prefix" \
    -Dcpp_args=-fno-omit-frame-pointer -Dc_args=-fno-omit-frame-pointer' bootstrap "$HARNESS"
fi
"$HARNESS/kx" ninja -C "$KLAW_WORK/build" src/nix/nix
"$KLAW_WORK/build/src/nix/nix" --version
echo "bootstrap: ready"
