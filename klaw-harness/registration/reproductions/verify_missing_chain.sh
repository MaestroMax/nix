#!/usr/bin/env bash
#VC: not a klaw result. A valid path whose files are gone, below another missing path that a present path still uses.
export NIX=${KLAW_WORK:-/home/user/klaw-work}/build/src/nix/nix NIX_CONFIG=$'substituters =\nbuild-users-group ='
root=$(mktemp -d /dev/shm/nixcase.XXXXXX); trap 'chmod -R u+w "$root"; rm -rf "$root"' EXIT
store="local?root=$root"
#VC: bottom <- middle <- top, made with toFile, so that no build is needed
"$NIX" --extra-experimental-features nix-command eval --store "$store" --raw --impure --expr '
  let bottom = builtins.toFile "bottom" "b"; middle = builtins.toFile "middle" "m ${bottom}"; in builtins.toFile "top" "t ${middle}"'
echo; for name in bottom middle; do rm -f "$root"/nix/store/*-$name; done
(exec -a nix-store "$NIX" --store "$store" --verify); echo "verify exit status: $?"
(exec -a nix-store "$NIX" --store "$store" --verify --repair); echo "verify --repair exit status: $?"
