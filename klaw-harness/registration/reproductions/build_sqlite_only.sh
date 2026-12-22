#!/usr/bin/env bash
#VC: usage: build_sqlite_only.sh name.cc output; needs only sqlite.cc and the nix utility library
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
exec "$HERE/../../kx" bash -c 'g++ -std=c++23 -g -O1 -w "$1" "$3/src/libstore/sqlite.cc" -I"$3/src/libstore/include" -o "$2" \
  $(pkg-config --cflags --libs nix-util sqlite3) $(pkg-config --libs-only-L nix-util | sed "s/-L/-Wl,-rpath,/g")' build "$1" "$2" "$HERE/../../.."
