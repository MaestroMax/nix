#!/usr/bin/env bash
#VC: usage: check.sh FLAKE_DIR NIX...   remembered call-depth failures and the wrong recursion error
flake=$1; shift
for nix in "$@"; do
  export HOME=$(mktemp -d) ; store=$(mktemp -d)
  options=(--extra-experimental-features "nix-command flakes" --store "local?root=$store")
  echo "== $($nix --version)"
  echo "check all:"; $nix flake check --no-build --keep-going "path:$flake" "${options[@]}" 2>&1 | grep -aE "error|stack overflow|max-call-depth" | sort | uniq -c | cut -c1-150 | head -6
  for name in 'let l = map (i: builtins.head l) [ 1 ]; in builtins.head l' 'let l = [ (builtins.head l) ]; in builtins.head l'; do
    $nix eval --extra-experimental-features nix-command --store dummy:// --expr "$name" 2>&1 | grep -aE "error:" | tail -1
  done
done
