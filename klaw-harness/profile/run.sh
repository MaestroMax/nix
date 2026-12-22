#!/usr/bin/env bash
#VC: usage: run.sh time   one unprofiled run into a new store
#VC:        run.sh perf   one profiled run, then the ranking of nix-owned functions
#VC: each call creates a new store directory under $KLAW_WORK/stores; nothing is deleted
set -euo pipefail
HARNESS=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
export KLAW_WORK=${KLAW_WORK:-/home/user/klaw-work}
mkdir -p "$KLAW_WORK/stores"
STORE=$(mktemp -d "$KLAW_WORK/stores/XXXXXX")
NIXPKGS=$(nix eval --raw --impure --expr "(builtins.fetchTree (builtins.fromJSON (builtins.readFile $HARNESS/../flake.lock)).nodes.nixpkgs.locked).outPath")
ln -sfn "$KLAW_WORK/build/src/nix/nix" "$KLAW_WORK/nix-instantiate"
COMMAND=("$KLAW_WORK/nix-instantiate" --store "$STORE" --option substitute false "$NIXPKGS/nixos" -A system
  -I "nixos-config=$HARNESS/profile/configuration.nix" -I "nixpkgs=$NIXPKGS")
if [ "${1:-time}" = perf ]; then
  cd "$KLAW_WORK"
  "$HARNESS/kx" perf record -e cpu-clock -F 2999 --call-graph fp -o nix.data -- "${COMMAND[@]}"
  "$HARNESS/kx" perf script -i nix.data --no-inline -F ip,sym,dso > script.txt 2>/dev/null
  python3 "$HARNESS/profile/rank.py"
else
  time "${COMMAND[@]}"
fi
