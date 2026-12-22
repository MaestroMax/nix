#!/usr/bin/env bash
#VC: a client that connects to the collector's root socket and leaves at once can abort the collector (gc.cc:476-518)
#VC: PRELOAD=repaired.so checks the explanation: with ../mutants/repaired-server.cc.patch the crash is gone
#VC: injected: _NIX_TEST_GC_SYNC_2, nix's own test hook, keeps the collection running, as a large store would
cd "$(dirname "$0")"; source ./environment.sh
nix store add-path environment.sh >/dev/null
mkfifo "$T/hold"
_NIX_TEST_GC_SYNC_2=$T/hold env ${PRELOAD:+LD_PRELOAD=$PRELOAD} nix-store --gc >"$T/log" 2>&1 & collector=$!
( sleep 16; timeout 5 bash -c "echo > $T/hold" ) 2>/dev/null &
while [ ! -S "$NIX_STATE_DIR/gc-socket/socket" ]; do sleep 0.05; done
chmod 755 "$T" "$T/var" "$NIX_STATE_DIR"
ls -l "$NIX_STATE_DIR/gc-socket/socket" | cut -c1-10
/usr/bin/env -u LD_LIBRARY_PATH /usr/bin/python3 - "$NIX_STATE_DIR/gc-socket/socket" $collector <<'P'
import os, socket, sys, time
#VC: give up root first: any local user can do this
os.setgroups([]); os.setgid(65534); os.setuid(65534)
address, collector = sys.argv[1], int(sys.argv[2])
workers = [os.fork() == 0 for _ in range(1)]
started, count = time.time(), 0
while time.time() - started < 12:
    client = socket.socket(socket.AF_UNIX)
    try:
        client.connect(address)
    except OSError:
        break
    client.close()
    count += 1
if not workers[0]:
    os.wait()
    print(f"user {os.getuid()}: stopped after {time.time() - started:.2f} s, {count} connections in this process")
P
wait $collector; echo "collector exit status: $? (134 is SIGABRT)"; grep -aE "terminate|exception|deleted" "$T/log" | head -3
