#VC: build the named reproductions next to their sources
cd "$(dirname "$0")"
work=/home/user/klaw-work/build/src
for program in "$@"; do
  ../../kx bash -c "g++ -std=c++23 -O1 -g -w -fno-access-control \$(pkg-config --cflags nix-store nix-util) $program.cc -o $program -Wl,--export-dynamic \
    \$(pkg-config --libs nix-store nix-util) -Wl,-rpath,$work/libstore -Wl,-rpath,$work/libutil" 2>&1 | grep -E "error|undefined" &
done
wait
