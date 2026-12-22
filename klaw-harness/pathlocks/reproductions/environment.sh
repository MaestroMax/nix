#VC: a private store directory, as the functional tests use; source this with a fresh directory as argument
export T=$1
mkdir -p $T/etc $T/home $T/tmp
export NIX_STORE_DIR=$T/store NIX_STATE_DIR=$T/var/nix NIX_LOG_DIR=$T/var/log NIX_LOCALSTATE_DIR=$T/var NIX_CONF_DIR=$T/etc HOME=$T/home TMPDIR=$T/tmp NIX_REMOTE=
unset NIX_USER_CONF_FILES NIX_CONFIG XDG_CACHE_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_DATA_HOME
cat > $T/etc/nix.conf <<F
sandbox = false
build-users-group =
substituters =
experimental-features = nix-command ca-derivations
F
NIX=/home/user/klaw-work/build/src/nix/nix
ln -sf $NIX $T/nix-build; ln -sf $NIX $T/nix-env; ln -sf $NIX $T/nix-store
