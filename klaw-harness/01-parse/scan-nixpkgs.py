#!/usr/bin/env python3
#VC: parse every nixpkgs file with the shipped parser and with each fixed parser, and list the files whose syntax tree changes
import os, subprocess, time
SCRATCH = "/tmp/claude-0/s/371169611920/scratchpad"
HERE = f"{SCRATCH}/harness/01-parse"
NIXPKGS = open(f"{SCRATCH}/nixpkgs-path").read().strip()

#VC: one printed syntax tree per file; a file that fails or crashes is recorded and skipped
def parse_all(files, variant):
    environment = dict(os.environ, NIX_REMOTE="dummy://", HOME=f"{HERE}/tmp")
    if variant:
        environment["LD_PRELOAD"] = f"{HERE}/mutants/{variant}.so"
    trees, position = {}, 0
    while position < len(files):
        chunk = files[position:position + 400]
        run = subprocess.run([f"{HERE}/tmp/nix-instantiate", "--parse", *chunk], env=environment, capture_output=True)
        lines = run.stdout.split(b"\n")[:-1]
        for file, line in zip(chunk, lines):
            trees[file] = line
        position += len(lines)
        if len(lines) < len(chunk):
            trees[files[position]] = b"FAILED %d" % run.returncode
            position += 1
    return trees

files = sorted(os.path.join(directory, name) for directory, _, names in os.walk(NIXPKGS) for name in names if name.endswith(".nix"))
started = time.time()
shipped = parse_all(files, None)
print(len(files), "files,", sum(tree.startswith(b"FAILED") for tree in shipped.values()), "failed,", f"{time.time() - started:.0f} s")
for variant in ("fix-inherit", "fix-strings"):
    fixed = parse_all(files, variant)
    changed = [file for file in files if fixed[file] != shipped[file]]
    print(variant, "changes", len(changed), "files")
    for file in changed[:40]:
        print("  ", file[len(NIXPKGS) + 1:])
