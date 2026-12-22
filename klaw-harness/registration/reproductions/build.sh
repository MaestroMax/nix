#!/usr/bin/env bash
#VC: usage: build.sh name.cc output; compiles a small program against the nix libraries that bootstrap.sh built
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
exec "$HERE/../../kx" bash -c 'g++ -std=c++23 -g -O1 -w "$1" -o "$2" $(pkg-config --cflags --libs nix-store nix-util sqlite3) \
  $(pkg-config --libs-only-L nix-store nix-util | sed "s/-L/-Wl,-rpath,/g")' build "$1" "$2"
