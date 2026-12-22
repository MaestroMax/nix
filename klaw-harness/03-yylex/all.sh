#!/usr/bin/env bash
cd "$(dirname "$0")"
cargo build 2>&1 | grep -E "^(warning|error)|Finished|-->" 
timeout 300 ./target/debug/nixklaw strict > strict.log 2>&1
./controls.sh > controls.log 2>&1
./target/debug/nixklaw position-table > misc.log 2>&1
for c in numbers keywords "pipes disabled" "integer limit"; do timeout 200 ./target/debug/nixklaw audit "$c" >> misc.log 2>&1; done
N=$(cat ../../nixpkgs-path)
./target/debug/nixklaw time $N/lib/types.nix $N/pkgs/top-level/all-packages.nix $N/pkgs/development/haskell-modules/hackage-packages.nix performance/*.nix > time.log 2>&1
echo done >> time.log
