#!/usr/bin/env bash
#VC: negative controls: build the harness against each mutated header and show the first failing rule
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for pair in ${1:-equal-by-hash:empty rehash-stops-at-nul:growth id-without-offset:empty chunk-count-rounds-down:vector text-stops-at-nul:empty}; do
  mutant=${pair%%:*}
  NIX_MUTANT_INCLUDE="$here/mutants/$mutant" CARGO_TARGET_DIR="$here/target-mutant" ../kx cargo build 2>&1 | grep -E '^error' 
  echo "== $mutant ($(basename ${pair##*:}))"
  timeout 120 ../kx ./target-mutant/debug/nixklaw "${pair##*:}" 2>&1 | grep -E 'FAIL|PASS|^[0-9]+:|terminate|nix' | cut -c1-200 | head -8
done
