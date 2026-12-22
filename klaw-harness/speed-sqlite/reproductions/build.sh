#!/usr/bin/env bash
#VC: usage: build.sh SOURCE.cc OUTPUT    compile one program against the nix build in $KLAW_WORK
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
exec "$HERE/../../kx" bash -c 'g++ -std=c++23 -O2 -w -fno-access-control "$1" -o "$2" $(pkg-config --cflags --libs nix-store nix-util) \
  $(pkg-config --libs-only-L nix-store nix-util | sed "s/-L/-Wl,-rpath,/g") -lsqlite3' build "$1" "$2"
