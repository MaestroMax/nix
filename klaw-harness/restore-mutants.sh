#!/usr/bin/env bash
#VC: usage: restore-mutants.sh DIRECTORY   rebuild each mutated nix source next to its .patch file
set -euo pipefail
HARNESS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
find "$1" -name '*.patch' | while read -r change; do
  original=$(sed -n '1s|^--- a/||p' "$change" | cut -f1)
  #VC: a patch with only a header line stands for an unchanged copy
  if grep -q '^@@' "$change"; then
    patch --quiet --output="${change%.patch}" "$HARNESS/../$original" "$change"
  else
    cp "$HARNESS/../$original" "${change%.patch}"
  fi
done
