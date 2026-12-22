cd "$(dirname "$0")"
../kx timeout 300 ./target/debug/nixklaw > full.log 2>&1
NAME_ORDER="d b whole c a" ../kx timeout 300 ./target/debug/nixklaw > full-other-order.log 2>&1
../kx timeout 300 env LD_PRELOAD=$PWD/mutants/checked.so ./target/debug/nixklaw > full-checked.log 2>&1
while [ ! -f mutants/built ]; do sleep 2; done
LINES_SHOWN=5 bash run_mutants.sh > mutants.log 2>&1
echo done > all.done
