#VC: a private store in a fresh directory, with the nix built by bootstrap.sh, or NIX_BINARY; source this
T=$(mktemp -d "${TMPDIR:-/tmp}/store-gc.XXXXXX")
mkdir -p "$T"/{etc,home,tmp,bin}
export NIX_STORE_DIR=$T/store NIX_STATE_DIR=$T/var/nix NIX_LOG_DIR=$T/var/log NIX_LOCALSTATE_DIR=$T/var NIX_CONF_DIR=$T/etc HOME=$T/home NIX_REMOTE=
unset NIX_USER_CONF_FILES NIX_CONFIG XDG_CACHE_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_DATA_HOME
cat > "$T/etc/nix.conf" <<F
sandbox = false
build-users-group =
substituters =
experimental-features = nix-command ca-derivations
F
for name in nix nix-store nix-build nix-instantiate nix-collect-garbage nix-daemon; do
  ln -s "${NIX_BINARY:-${KLAW_WORK:-/home/user/klaw-work}/build/src/nix/nix}" "$T/bin/$name"
done
export PATH=$T/bin:$PATH
#VC: the scratch directory is ours, but the store in it is read-only
trap 'kill $(jobs -p) 2>/dev/null; chmod -R u+w "$T"; rm -rf "$T"' EXIT
