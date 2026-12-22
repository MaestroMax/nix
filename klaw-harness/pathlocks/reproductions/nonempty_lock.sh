#VC: a profile lock file with content, for example flake.lock when the profile is called "flake"
source ./environment.sh $(mktemp -d /tmp/pathlocks.XXXXXX)
cd $T; mkdir work; cd work
$T/nix-env -p ./flake --list-generations; echo "without a lock file: exit $?"
echo '{ "nodes": {} }' > flake.lock
$T/nix-env -p ./flake --list-generations & process=$!
sleep 2; read -r _ _ _ _ _ _ _ _ _ _ _ _ _ user system _ < /proc/$process/stat; echo "after 2 s: CPU ticks user $user system $system"
kill -INT $process; sleep 1; kill -TERM $process; sleep 1
kill -0 $process && echo "still running 2 s after SIGINT and 1 s after SIGTERM"
kill -KILL $process; wait $process; echo "exit $? (137 is SIGKILL)"
