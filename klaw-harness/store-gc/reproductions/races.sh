#!/usr/bin/env bash
#VC: build races.cc if needed and run one race in a private store: races.sh NAME
#VC: names: acknowledged-then-recorded, interrupted-acknowledgement, temporary-link, cached-lookup, cached-lookup daemon
cd "$(dirname "$0")"
work=${KLAW_WORK:-/home/user/klaw-work}/build/src
if [ ! -e races ] || [ races.cc -nt races ]; then
  ../../kx bash -c "g++ -std=c++23 -O1 -g -w \$(pkg-config --cflags nix-store nix-util) races.cc -o races -Wl,--export-dynamic \
    \$(pkg-config --libs nix-store nix-util) -Wl,-rpath,$work/libstore -Wl,-rpath,$work/libutil" 2>&1 | grep -E "error|undefined" && exit 1
fi
[ "$1" = build ] && exit
source ./environment.sh
if [ "$2" = daemon ]; then
  export NIX_DAEMON_SOCKET_PATH=$T/daemon-socket
  #VC: create the database first, or the daemon waits to migrate it while races has it open
  nix-store --verify 2>/dev/null
  nix-daemon >"$T/log" 2>&1 &
  while [ ! -S "$T/daemon-socket" ]; do sleep 0.05; done
fi
timeout -k 2 20 ./races "$@" 2>&1 | sed "s#$T/##g"
