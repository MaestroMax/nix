#!/usr/bin/env bash
#VC: usage: parser-mutant.sh <mutated parser-state.hh> <output.so>
#VC: recompiles the generated parser against a mutated parser-state.hh; LD_PRELOAD the result to override the shipped parser
S=/tmp/claude-0/s/371169611920/scratchpad
exec $S/harness/kx python3 - "$@" <<'P'
import json, os, shlex, shutil, subprocess, sys, tempfile
mutated, output = map(os.path.abspath, sys.argv[1:3])
scratch = "/tmp/claude-0/s/371169611920/scratchpad"
entries = json.load(open(f"{scratch}/build/compile_commands.json"))
entry = next(entry for entry in entries if entry["output"].endswith("parser-tab.cc.o"))
words, keep, skip = shlex.split(entry["command"]), [], False
for word in words:
    if skip:
        skip = False
        continue
    if word in ("-o", "-MF", "-MQ", "-include"):
        skip = True
        continue
    if word in ("-c", "-MD", "-MMD", "-Winvalid-pch", "-O3", entry["file"]) or word.startswith("-Werror"):
        continue
    keep.append(word)
with tempfile.TemporaryDirectory(dir=os.path.dirname(output)) as include:
    os.makedirs(f"{include}/nix/expr")
    shutil.copy(mutated, f"{include}/nix/expr/parser-state.hh")
    source = os.path.realpath(os.path.join(entry["directory"], entry["file"]))
    keep[1:1] = [f"-I{include}"]
    keep += [*os.environ.get("PARSER_FLAGS", "-O1").split(), "-w", "-fPIC", "-shared", source, "-o", output]
    sys.exit(subprocess.run(keep, cwd=entry["directory"]).returncode)
P
