#!/usr/bin/env bash
#VC: the profiled workload (NixOS system instantiation) with Bindings::get replaced by a counting copy; private store
S=/tmp/claude-0/s/371169611920/scratchpad
D=$S/harness/08-bindings-get
NIXPKGS=$(cat $S/nixpkgs-path)
export HOME=$D/home LOOKUP_REPORT=$D/lookup/report.txt
exec env "$@" $D/lookup/bin/nix-instantiate --store $D/home/nixos-store --option substitute false "$NIXPKGS/nixos" -A system \
  -I nixos-config=$S/profile/configuration.nix -I nixpkgs=$NIXPKGS
