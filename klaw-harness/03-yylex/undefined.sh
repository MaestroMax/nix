cd "$(dirname "$0")"
echo "hardening: $NIX_HARDENING_ENABLE"
nm -D mutants/undefined.so | grep ubsan | head
S=/tmp/claude-0/s/371169611920/scratchpad
python3 - <<'P' > /dev/null
P
export NIX_HARDENING_ENABLE=""
d=$(ls -td mutants/tmp* | tail -1)
python3 - "$PWD/$d" "$PWD/mutants/undefined.so" <<'P'
import json, shlex, subprocess, sys
directory, output = sys.argv[1:]
build="/tmp/claude-0/s/371169611920/scratchpad/build"
entry=next(e for e in json.load(open(f"{build}/compile_commands.json")) if e["file"].endswith("lexer-tab.cc"))
words, keep, skip = shlex.split(entry["command"]), [], False
for w in words:
    if skip: skip=False
    elif w in ("-o","-MF","-MQ","-include"): skip=True
    elif w in ("-c","-MD",entry["file"]) or w.startswith("-Werror"): pass
    else: keep.append(w)
sys.exit(subprocess.run(keep+["-w","-shared","-O1","-fsanitize=undefined","-I/home/user/nix/src/libexpr","/home/user/nix/src/libexpr/lexer-helpers.cc","-o",output],cwd=build).returncode)
P
nm -D mutants/undefined.so | grep ubsan | head
env LD_PRELOAD=$PWD/mutants/undefined.so ./target/debug/nixklaw show 'x: x'
