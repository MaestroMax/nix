#!/usr/bin/env bash
#VC: SIGUSR1 while the collector waits for gc.lock makes it collect without the lock (pathlocks.cc:55-63, gc.cc:408)
cd "$(dirname "$0")"; source ./environment.sh
path=$(nix store add-path environment.sh)
( flock -s 9; echo "holder: has gc.lock"; sleep 4; echo "holder: releases gc.lock; path exists: $(test -e "$path" && echo yes || echo no)" ) 9<>"$NIX_STATE_DIR/gc.lock" &
sleep 0.5
nix-store --gc 2>&1 | sed 's/^/collector: /' & 
sleep 1.5
[ "$1" = control ] || { echo "sending SIGUSR1"; pkill -USR1 -f "^nix-store --gc" ; }
wait %2 2>/dev/null; wait %1
