#!/usr/bin/env bash
#VC: reproduce each finding with the nix binary built by ../../bootstrap.sh, in a throwaway store on /dev/shm
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); cd "$here"
NIX=${NIX:-${KLAW_WORK:-/home/user/klaw-work}/build/src/nix/nix}
ROOT=/dev/shm/r
export NIX_STORE_DIR=$ROOT/store NIX_STATE_DIR=$ROOT/var NIX_LOG_DIR=$ROOT/log NIX_CONF_DIR=$ROOT/conf HOME=$ROOT/home NIX_REMOTE=
unset NIX_PATH NIX_USER_CONF_FILES NIX_CONFIG
EVALUATION="local?store=$ROOT/store&real=$ROOT/eval/store&state=$ROOT/eval/var&log=$ROOT/eval/log"

#VC: an empty store whose directory needs no sandbox; the argument is the list of experimental features
fresh() {
  chmod -R u+w $ROOT 2>/dev/null; rm -rf $ROOT; mkdir -p $ROOT/{store,var,conf,home}
  printf '%s\n' "experimental-features = nix-command ${1-ca-derivations dynamic-derivations impure-derivations}" \
    "sandbox = false" "build-users-group =" "substituters =" > $ROOT/conf/nix.conf
}
nix() { timeout 60 "$NIX" "$@"; }
corrupt() { chmod u+w "$1"; echo CORRUPT > "$1"; chmod u-w "$1"; }

echo "=== 1. --repair leaves the corruption when ca-derivations is on"
for features in "" "ca-derivations"; do
  fresh "$features"; path=$(nix build -f ca.nix ia --no-link --print-out-paths 2>/dev/null); corrupt "$path"
  nix build -f ca.nix ia --no-link --repair 2>/dev/null; echo "features '$features': exit $?, content now: $(cat "$path")"
done
echo "=== 2. --repair of one output needs the build trace of the others"
fresh; nix build -f ca.nix c --no-link 2>/dev/null
resolved=$(grep -L -e '-b.drv' $ROOT/store/*-c.drv)
nix store build-trace delete "$resolved^dev"; nix build -f ca.nix c^out --no-link --repair 2>&1 | grep error
echo "=== 3. --rebuild never works for content-addressed or deferred derivations with inputs"
fresh; nix build -f ca.nix b deferred --no-link 2>/dev/null
for name in b deferred; do nix build -f ca.nix $name --no-link --rebuild 2>&1 | grep error; done
echo "=== 4. --rebuild and --repair fail with a separate evaluation store"
fresh ""; nix build -f ca.nix ia --no-link --eval-store "$EVALUATION" 2>/dev/null; echo "plain build: exit $?"
for flag in --rebuild --repair; do nix build -f ca.nix ia --no-link $flag --eval-store "$EVALUATION" 2>&1 | grep error; done
echo "=== 5. dynamic derivations fail with a separate evaluation store"
fresh; nix build -f dynamic.nix wrapper --no-link --eval-store "$EVALUATION" 2>&1 | grep error
echo "=== 6. one build runs an impure derivation twice"
fresh; nix build -f twice-dynamic.nix top --no-link 2>/dev/null; cat $ROOT/buildlog
echo "=== 7. --keep-going stops everything on an error that is not a failed build"
fresh ""; nix build -f keep.nix second third --no-link 2>/dev/null; : > $ROOT/buildlog
nix build -f keep.nix first second third --no-link --rebuild --keep-going > /dev/null 2>&1; echo "exit $?, rechecked: '$(tr '\n' ' ' < $ROOT/buildlog)'"
chmod -R u+w $ROOT; rm -rf $ROOT
