#!/usr/bin/env bash
#VC: usage: KLAW_WORK=<build of idea 1> mutants.sh <checkout with idea 1> <nixklaw binary>
#VC: every broken version of idea 1 must FAIL the model; the unchanged copy must PASS, which shows that preloading itself is harmless
set -uo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CHECKOUT=$1 BINARY=$2
export KLAW_WORK
WORK=$(mktemp -d)
cp -r "$HERE/mutants" "$WORK/mutants"
"$HERE/../../restore-mutants.sh" "$WORK/mutants"
cp "$CHECKOUT/src/libstore/local-store.cc" "$WORK/mutants/unchanged.cc"
#VC: the library already registers this store type; a second registration from the preloaded copy would be refused
sed -i '/^static RegisterStoreImplementation/d' "$WORK"/mutants/*.cc
for source in "$WORK"/mutants/*.cc; do
  "$CHECKOUT/klaw-harness/mutant.sh" src/libstore/local-store.cc "$source" "${source%.cc}.so" 2> "${source%.cc}.log" &
done
wait
for source in "$WORK"/mutants/*.cc; do
  (timeout 280 "$HERE/../../kx" env LD_PRELOAD="${source%.cc}.so" "$BINARY" 3 1 > "${source%.cc}.out" 2>&1) &
done
wait
for source in "$WORK"/mutants/*.cc; do
  echo "$(basename "${source%.cc}"): $(tail -1 "${source%.cc}.out")"
done
