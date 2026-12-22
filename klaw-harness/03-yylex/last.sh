cd "$(dirname "$0")"
cargo build 2>&1 | grep -E "^(warning|error)|Finished"
N=$(cat ../../nixpkgs-path)
FILES="$N/lib/types.nix $N/pkgs/top-level/all-packages.nix $N/pkgs/development/haskell-modules/hackage-packages.nix $N/nixos/modules/services/web-servers/nginx/default.nix"
./target/debug/nixklaw time $FILES performance/*.nix
UBSAN_OPTIONS=print_stacktrace=0 env LD_PRELOAD=$PWD/mutants/undefined.so ./target/debug/nixklaw show 'x: x'
for f in $FILES performance/select-10000.nix; do env LD_PRELOAD=$PWD/mutants/count.so ./target/debug/nixklaw count $f; done
