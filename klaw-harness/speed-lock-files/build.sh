#!/usr/bin/env bash
#VC: build the mutants, the store benchmark and a wrapped nix-instantiate per mutant, all under $KLAW_WORK/lock-files
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export KLAW_WORK=${KLAW_WORK:-/home/user/klaw-work}
OUTPUT=$KLAW_WORK/lock-files
mkdir -p "$OUTPUT"
for mutant in "$HERE"/mutants/*.cc; do
  name=$(basename "$mutant" .cc)
  "$HERE/../mutant.sh" src/libstore/unix/pathlocks.cc "$mutant" "$OUTPUT/$name.so" &
  mkdir -p "$OUTPUT/$name"
  printf '#!/bin/bash\nexport LD_PRELOAD=%s\nexec -a nix-instantiate %s "$@"\n' "$OUTPUT/$name.so" "$KLAW_WORK/build/src/nix/nix" > "$OUTPUT/$name/run"
  chmod +x "$OUTPUT/$name/run"
  ln -sfn "$OUTPUT/$name/run" "$OUTPUT/$name/nix-instantiate"
done
"$HERE/../kx" bash -c 'g++ -std=c++23 -O2 -w "$1/add-texts.cc" $(pkg-config --cflags --libs nix-store nix-util) -o "$2/add-texts" \
  $(pkg-config --libs-only-L nix-store nix-util | sed "s/-L/-Wl,-rpath,/g")' build "$HERE" "$OUTPUT" &
failed=0
for job in $(jobs -p); do wait "$job" || failed=1; done
ls -la "$OUTPUT"
exit $failed
