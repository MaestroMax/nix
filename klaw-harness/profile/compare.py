#!/usr/bin/env python3
#VC: usage: compare.py BASELINE_WORK CANDIDATE_WORK [--mode evaluate|full] [--pairs 10]
#VC: alternates the two builds, checks that both give the same derivation path, and compares CPU and wall time
import argparse, json, math, pathlib, random, resource, statistics, subprocess, sys, tempfile, time

parser = argparse.ArgumentParser()
parser.add_argument("baseline")
parser.add_argument("candidate")
parser.add_argument("--mode", choices=["evaluate", "full"], default="evaluate")
parser.add_argument("--pairs", type=int, default=10)
arguments = parser.parse_args()
if arguments.pairs < 6:
    sys.exit("at least 6 pairs are needed for a 95% interval, 10 or more are better")

harness = pathlib.Path(__file__).resolve().parent.parent
locked = json.loads((harness.parent / "flake.lock").read_text())["nodes"]["nixpkgs"]["locked"]
expression = f"(builtins.fetchTree (builtins.fromJSON ''{json.dumps(locked)}'')).outPath"
nixpkgs = subprocess.check_output(["nix", "eval", "--raw", "--impure", "--expr", expression], text=True)


#VC: exact, distribution-free interval for a median: drop as many extreme values per side as a fair coin allows at 95%
def median_interval(values):
    count, dropped, tail = len(values), 0, 1
    while 2 * (tail + math.comb(count, dropped + 1)) / 2**count <= 0.05:
        dropped += 1
        tail += math.comb(count, dropped)
    return sorted(values)[dropped], sorted(values)[count - 1 - dropped]


#VC: one run in a new store directory; returns (cpu seconds, wall seconds, derivation path)
def run(work):
    stores = pathlib.Path(work) / "stores"
    stores.mkdir(exist_ok=True)
    link = pathlib.Path(work) / "nix-instantiate"
    if not link.is_symlink():
        link.symlink_to(pathlib.Path(work).resolve() / "build/src/nix/nix")
    command = [str(link), "--store", tempfile.mkdtemp(dir=stores), "--option", "substitute", "false",
               f"{nixpkgs}/nixos", "-A", "system", "-I", f"nixos-config={harness}/profile/configuration.nix",
               "-I", f"nixpkgs={nixpkgs}"]
    if arguments.mode == "evaluate":
        command.append("--readonly-mode")
    before, start = resource.getrusage(resource.RUSAGE_CHILDREN), time.perf_counter()
    output = subprocess.run(command, check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    wall, after = time.perf_counter() - start, resource.getrusage(resource.RUSAGE_CHILDREN)
    return after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime, wall, output.strip()


works = {"baseline": arguments.baseline, "candidate": arguments.candidate}
paths = {run(work)[2] for work in works.values()}  #VC: warm-up, also the correctness check
if len(paths) != 1:
    sys.exit(f"DIFFERENT OUTPUT, timings are meaningless: {paths}")
print("same derivation:", *paths)
samples = {name: [] for name in works}
for _ in range(arguments.pairs):
    for name in random.sample(sorted(works), 2):
        samples[name].append(run(works[name])[:2])
for index, label in enumerate(["cpu", "wall"]):
    baseline = [sample[index] for sample in samples["baseline"]]
    candidate = [sample[index] for sample in samples["candidate"]]
    differences = [100 * (new - old) / old for old, new in zip(baseline, candidate)]
    low, high = median_interval(differences)
    print(f"{label:4}  baseline {statistics.median(baseline):.3f}s  candidate {statistics.median(candidate):.3f}s  "
          f"change {statistics.median(differences):+.2f}%  95% interval [{low:+.2f}%, {high:+.2f}%]")
