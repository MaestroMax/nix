#VC: nix itself leaves a lock file with content when it may not unlink it; here a user without write access to the directory
source ./environment.sh $(mktemp -d /tmp/pathlocks.XXXXXX)
cp -L $NIX $T/nix-env.real 2>/dev/null
mkdir $T/shared; touch $T/shared/p.lock; chmod 755 $T $T/shared
chown -R nobody $T/etc $T/home $T/tmp $T/shared/p.lock; mkdir -p $T/store $T/var; chown nobody $T/store $T/var
as_nobody() { setpriv --reuid=nobody --clear-groups "$@"; }
for attempt in 1 2; do
  as_nobody timeout -s KILL 3 $T/nix-env -p $T/shared/p --list-generations; echo "attempt $attempt: exit $?, lock file size $(stat -c %s $T/shared/p.lock)"
done
