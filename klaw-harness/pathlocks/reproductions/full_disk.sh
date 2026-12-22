#VC: argument "full" fills the small file system first, anything else does not
directory=$(mktemp -d /tmp/pathlocks.XXXXXX)
mount -t tmpfs -o size=64k tmpfs $directory || exit 1
[ "$1" = full ] && dd if=/dev/zero of=$directory/filler bs=4k 2>/dev/null
../../kx ./full_disk $directory
umount $directory
