#!/usr/bin/env bash
#VC: order of the database commit, any fsync, and the deletion of files, seen by strace (local-store.cc:547, gc.cc:767-768)
cd "$(dirname "$0")"; source ./environment.sh
path=$(nix store add-path environment.sh)
strace -f -y -e trace=fsync,fdatasync,sync_file_range,pwrite64,unlink,unlinkat,rename -o "$T/trace" nix-store --gc >/dev/null 2>&1
grep -nE "sync|db.sqlite-wal|$(basename "$path")" "$T/trace" | sed -E "s#$T/##g; s/\"[^\"]*\\\\[^\"]*\"\.*/DATA/" | cut -c1-150
