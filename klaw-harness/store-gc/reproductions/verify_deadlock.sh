#!/usr/bin/env bash
#VC: verify --repair holds the collector's lock (local-store.cc:1446), then waits for an automatic collection that needs it
#VC: injected: _NIX_TEST_FREE_SPACE_FILE, nix's own test hook, pretends that the disk is nearly full
#VC: argument: the min-free setting; 0 is the control
cd "$(dirname "$0")"; source ./environment.sh
path=$(nix store add-path environment.sh)
nix copy --to "file://$T/cache" "$path"
chmod u+w "$path"; echo damaged >> "$path"; chmod u-w "$path"
echo 100 > "$T/free"
_NIX_TEST_FREE_SPACE_FILE=$T/free timeout -k 3 "${WAIT:-15}" nix-store --verify --check-contents --repair \
  --option substituters "file://$T/cache" --option require-sigs false --option min-free "${1:-1000}" --option max-free 2000 2>&1 | tail -5
echo "exit status: ${PIPESTATUS[0]} (137 means that it hung and ignored SIGTERM, so it had to be killed)"
