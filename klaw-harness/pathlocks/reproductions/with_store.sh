#VC: usage: with_store.sh PROGRAM MODE: a new store with one path in it, then the program; the directory is left behind
cd "$(dirname "$0")"
nix=/home/user/klaw-work/build/src/nix/nix
directory=$(mktemp -d /dev/shm/pathlocks.XXXXXX)
echo hello > $directory/hello
path=$(../../kx $nix store add --extra-experimental-features nix-command --store "local?root=$directory" $directory/hello 2>/dev/null)
timeout 12 ../../kx ./$1 $2 $directory $path $nix 2>&1
echo "exit $?"
