#VC: a floating content-addressed build whose output path equals that of a fixed-output build in the same nix process
source ./environment.sh $(mktemp -d /tmp/pathlocks.XXXXXX)
echo content > $T/content
hash=$($NIX hash path $T/content)
start=$(date +%s)
timeout -s KILL ${2:-25} $T/nix-build --no-out-link -j 2 same_output.nix --argstr fixedName $1 --argstr hash $hash > $T/log 2>&1 &
job=$!
sleep 12
process=$(pgrep -f "nix-build --no-out-link -j 2 same_output.nix --argstr fixedName $1 " | while read p; do [ "$(readlink /proc/$p/exe)" = "$NIX" ] && echo $p; done | head -1)
[ -n "$process" ] && { echo "after 12 s still running, waiting in: $(cat /proc/$process/wchan) syscall $(cut -d' ' -f1 /proc/$process/syscall)"; grep "$(cut -d' ' -f1 /proc/$process/syscall)" /dev/null; grep -E " $process " /proc/locks; ls -l /proc/$process/fd | grep same.lock; echo "children: $(pgrep -P $process | wc -l)"; }
wait $job; echo "fixedName=$1: exit $? after $(( $(date +%s) - start )) s"; cat $T/log | sed "s|$T|T|g"
