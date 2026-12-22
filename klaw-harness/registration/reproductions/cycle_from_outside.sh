#!/usr/bin/env bash
#VC: two paths that refer to each other, given to `nix-store --load-db`; then what other commands do with that store
export NIX=${KLAW_WORK:-/home/user/klaw-work}/build/src/nix/nix NIX_CONFIG=$'substituters =\nbuild-users-group ='
root=$(mktemp -d /dev/shm/nixcase.XXXXXX); trap 'chmod -R u+w "$root"; rm -rf "$root"' EXIT
store="local?root=$root"
a=/nix/store/00000000000000000000000000000000-a b=/nix/store/11111111111111111111111111111111-b
old_command() { local name=$1; shift; (exec -a "$name" "$NIX" --store "$store" "$@"); echo "[$name $* -> exit $?]"; }
old_command nix-store --verify 2>/dev/null
mkdir -p "$root/nix/store"; echo a > "$root$a"; echo b > "$root$b"
hash=$(sha256sum /dev/null | cut -d' ' -f1)
printf '%s\n' "$a" "$hash" 100 "" 1 "$b"  "$b" "$hash" 100 "" 1 "$a" | old_command nix-store --load-db
old_command nix-store --query --references "$a"
old_command nix-store --query --references "$b"
old_command nix-store --delete "$a"
old_command nix-store --gc
