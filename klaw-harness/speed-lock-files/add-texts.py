#!/usr/bin/env python3
#VC: usage: add-texts.py STORES_DIRECTORY [count] [rounds] ; compares the mutants against "unchanged" with add-texts, in random order
import os, pathlib, random, statistics, subprocess, sys, tempfile

output = pathlib.Path(os.environ.get("KLAW_WORK", "/home/user/klaw-work")) / "lock-files"
stores, count, rounds = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else "2000", int(sys.argv[3]) if len(sys.argv) > 3 else 10
variants = {"unchanged": "unchanged", "unchanged again": "unchanged", "extend_marker": "extend_marker",
            "no_marker_unsafe": "no_marker_unsafe", "no_locks_unsafe": "no_locks_unsafe"}
samples = {name: [] for name in variants}
for _ in range(rounds):
    for name in random.sample(sorted(variants), len(variants)):
        environment = dict(os.environ, LD_PRELOAD=str(output / f"{variants[name]}.so"))
        root = tempfile.mkdtemp(dir=stores)
        text = subprocess.run([output / "add-texts", root, count], env=environment, check=True, text=True, stdout=subprocess.PIPE).stdout
        samples[name].append(1e6 * float(text.splitlines()[0].split()[1]) / int(count))
base = samples["unchanged"]
print(f"{stores}: CPU microseconds per new text, {count} texts, {rounds} rounds; median difference and full range of paired differences")
for name, values in samples.items():
    differences = sorted(value - reference for value, reference in zip(values, base))
    print(f"{name:18} {statistics.median(values):8.1f}  {statistics.median(differences):+7.1f}  [{differences[0]:+.1f}, {differences[-1]:+.1f}]")
