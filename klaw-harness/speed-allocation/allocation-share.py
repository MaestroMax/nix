#VC: usage: allocation-share.py script.txt; splits samples into collection, allocation (by nix caller) and the rest
import collections, re, sys
samples = [s for s in open(sys.argv[1], errors="replace").read().split("\n\n") if s.strip()]
collection = allocation = mutator_tls = 0
leaf = collections.Counter(); owner = collections.Counter(); wrapper = 0
for sample in samples:
    frames = [re.match(r"\s*[0-9a-f]+\s+(.*) \((.*)\)\s*$", line) for line in sample.splitlines() if line.strip()]
    frames = [(m.group(1), m.group(2)) for m in frames if m]
    names = " ".join(f[0] for f in frames)
    in_gc = any("libgc.so" in f[1] for f in frames)
    if re.search(r"GC_try_to_collect_inner|GC_stopped_mark|GC_mark_thread|GC_help_marker|GC_finish_collection|GC_collect_or_expand|GC_mark_local|GC_do_local_mark", names):
        collection += 1; continue
    first = next((f[0] for f in frames if "/build/src/" in f[1]), "?")
    if in_gc or (frames and "tls_get_addr" in frames[0][0]) or first in ("nix::EvalState::allocValue()", "nix::EvalMemory::allocBindings(unsigned long)"):
        allocation += 1; owner[first[:80]] += 1; leaf[re.sub(r"\+0x.*", "", frames[0][0])[:60]] += 1
n = len(samples)
print(f"samples {n}  collection {100*collection/n:.2f}%  allocation outside collection {100*allocation/n:.2f}%")
print("-- by nix function"); [print(f"{100*c/n:6.2f}  {k}") for k, c in owner.most_common(12)]
print("-- by leaf"); [print(f"{100*c/n:6.2f}  {k}") for k, c in leaf.most_common(18)]
