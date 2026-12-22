#!/usr/bin/env bash
#VC: --eval-store naming the same store opens a second LocalStore, which unlinks the first one's temporary roots file (gc.cc:58-86)
#VC: the evaluator adds a file, then a build during evaluation opens the second store, then a collection runs in another process
#VC: argument "control" evaluates without --eval-store
cd "$(dirname "$0")"; source ./environment.sh
mkfifo "$T/started" "$T/continue"
cat > "$T/build.nix" <<F
let
  early = builtins.toFile "early" "added first";
  during = derivation { name = "during"; system = "x86_64-linux"; builder = "/bin/sh";
    args = [ "-c" "echo > $T/started; read line < $T/continue; echo 1 > \$out" ]; };
in builtins.seq early (builtins.seq (import during)
  (derivation { name = "last"; system = "x86_64-linux"; builder = "/bin/sh"; inherit early; }).drvPath)
F
[ "$1" = control ] && options=() || options=(--eval-store local --store local)
nix eval --impure "${options[@]}" -f "$T/build.nix" >"$T/log" 2>&1 & evaluation=$!
read -r line < "$T/started"
echo "store files before the collection: $(ls "$NIX_STORE_DIR" | sed 's/^[^-]*-//' | tr '\n' ' ')"
nix-store --gc 2>&1 | grep -E "^deleting '" | sed "s#$T/##"
echo > "$T/continue"; wait $evaluation; echo "evaluation exit status: $?"; tail -2 "$T/log" | sed "s#$T/##"
