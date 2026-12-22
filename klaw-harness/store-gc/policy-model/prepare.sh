#!/usr/bin/env bash
#VC: instantiate graph.nix into the store root given as the argument, with the nix built by bootstrap.sh
cd "$(dirname "${BASH_SOURCE[0]}")"
LINK=$(mktemp -d)/nix-instantiate
ln -s "${KLAW_WORK:-/home/user/klaw-work}/build/src/nix/nix" "$LINK"
NIX_CONFIG="extra-experimental-features = ca-derivations" ../../kx "$LINK" --store "local?root=$1" graph.nix
