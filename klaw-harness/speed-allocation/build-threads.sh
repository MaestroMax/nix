#!/usr/bin/env bash
#VC: usage: KLAW_WORK=... build-threads.sh OUTPUT   compiles threads.cc against the nix build in KLAW_WORK
D=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
exec "$D/../kx" bash -c 'g++ -std=c++23 -O1 -g -w "$1/threads.cc" -o "$2" $(pkg-config --cflags --libs nix-expr nix-store nix-util nix-fetchers bdw-gc) -Wl,-rpath,$(pkg-config --libs-only-L nix-expr | sed "s/-L//g; s/ *$//; s/ \+/:/g")' build "$D" "$1"
