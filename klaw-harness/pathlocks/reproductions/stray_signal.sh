#VC: SIGUSR1 while nix waits for a lock that another process holds
source ./environment.sh $(mktemp -d /tmp/pathlocks.XXXXXX)
touch $T/profile.lock
( flock 9; echo "holder: has the lock"; sleep 4; echo "holder: still has the lock, releasing" ) 9<> $T/profile.lock & holder=$!
sleep 0.5
$T/nix-env -p $T/profile --list-generations & process=$!
( while kill -0 $process 2>/dev/null; do sleep 0.05; done; echo "nix-env: finished; lock file exists: $(test -e $T/profile.lock && echo yes || echo no)" ) &
sleep 1.5; kill -0 $process && echo "nix-env: waiting"; [ "$1" = signal ] && { echo "sending SIGUSR1"; kill -USR1 $process; }
wait $process; echo "nix-env: exit $?"; wait
