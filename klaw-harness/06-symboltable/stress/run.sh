#!/usr/bin/env bash
#VC: build and run the thread stress test (optimised, then ThreadSanitizer) and the micro-benchmark
cd "$(dirname "$0")"
flags="-std=c++23 -g -w $(pkg-config --cflags --libs nix-expr nix-store nix-util)"
rpath=$(pkg-config --libs-only-L nix-expr nix-store nix-util | sed 's/-L/-Wl,-rpath,/g')
bump=/home/user/nix/src/libutil/bump-memory-resource.cc
case "$1" in
stress) g++ -O2 stress.cc -o stress $flags $rpath && timeout 200 ./stress 150000 8 10 ;;
thread) g++ -O1 -fsanitize=thread stress.cc -o stress-thread $flags $rpath && timeout 400 ./stress-thread 120000 4 2 ;;
control-index) g++ -O2 -I../mutants/racy-index stress.cc -o stress-mutant $flags $rpath && timeout 60 ./stress-mutant 150000 8 2 ;;
control-publish) g++ -O1 -fsanitize=thread -DPUBLISH_ORDER=std::memory_order_relaxed stress.cc -o stress-thread-mutant $flags $rpath && timeout 200 ./stress-thread-mutant 120000 4 1 ;;
bench) g++ -O3 -fno-omit-frame-pointer bench.cc -o bench $flags $rpath && timeout 100 ./bench ;;
esac
