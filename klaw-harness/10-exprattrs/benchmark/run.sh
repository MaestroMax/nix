#!/usr/bin/env bash
#VC: best user time of 5 runs per file, shipped code and (optionally) variants of the mutated object
here=$(dirname "$(realpath "$0")")
export NIX_REMOTE=dummy:// TIMEFORMAT=%U
nix=/tmp/claude-0/s/371169611920/scratchpad/build/src/nix/nix
for file in "$here"/dynamic-*.nix "$here"/wide-*.nix; do
  line="$(basename "$file")"
  for variant in shipped none sorted-insertion; do
    preload=""; [ $variant != shipped ] && preload="$here/../mutant/mutant.so"
    best=$(for i in 1 2 3; do { time env MUTATION=$variant LD_PRELOAD=$preload $nix --extra-experimental-features nix-command eval -f "$file" >/dev/null 2>&1; } 2>&1; done | sort -n | head -1)
    line="$line $variant=$best"
  done
  echo "$line"
done
