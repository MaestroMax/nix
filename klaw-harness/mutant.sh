#!/usr/bin/env bash
#VC: usage: mutant.sh <original path under src/> <mutated copy> <output.so>
#VC: recompiles one nix .cc file with its real flags into a shared object; LD_PRELOAD it to override the shipped code
HARNESS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
export REPOSITORY=$(cd "$HARNESS/.." && pwd)
exec "$HARNESS/kx" python3 - "$@" <<'P'
import json, os, shlex, subprocess, sys
original, mutated, output = sys.argv[1:4]
repository = os.path.realpath(os.environ["REPOSITORY"])
work = os.environ["KLAW_WORK"]
original = os.path.realpath(os.path.join(repository, original))
for entry in json.load(open(f"{work}/build/compile_commands.json")):
    listed = os.path.realpath(os.path.join(entry["directory"], entry["file"]))
    if listed == original:
        break
    #VC: unity builds list a generated file that #includes the originals
    if "unity" in listed and os.path.exists(listed) and \
            "/" + os.path.relpath(original, repository) + ">" in open(listed).read():
        break
else:
    sys.exit(f"no compile command for {original}")
words = shlex.split(entry["command"])
keep, skip = [], False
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
keep += ["-O1", "-w", "-fPIC", "-shared", "-iquote", os.path.dirname(original), "-I" + os.path.dirname(original), "--embed-dir=" + os.path.dirname(original),
         os.path.abspath(mutated), "-o", os.path.abspath(output)]
sys.exit(subprocess.run(keep, cwd=entry["directory"]).returncode)
P
