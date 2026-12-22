#VC: split the callFunction samples by leaf address and by the library function called directly from it
import collections, re
leaf = collections.Counter(); direct = collections.Counter(); own = collections.Counter(); callers_get = collections.Counter(); total = 0
name = "nix::EvalState::callFunction("
frame = re.compile(r"\s*([0-9a-f]+)\s+(.*) \((.*)\)\s*$")
sample = []
def finish(sample):
    global total
    if not sample: return
    total += 1
    if sample[0][1].startswith("nix::EvalState::callFunction"):
        leaf[sample[0][0]] += 1
    position = next((i for i, f in enumerate(sample) if "scratchpad/build/" in f[2]), None)
    if position is not None and sample[position][1].startswith("nix::EvalState::callFunction"):
        direct["self" if position == 0 else "+".join(f[1] for f in reversed(sample[:position]) )[:90]] += 1
    if sample[0][1].startswith("nix::Bindings::get") and len(sample) > 1:
        callers_get[sample[1][1][:60]] += 1
for line in open("profile/script.txt", errors="replace"):
    m = frame.match(line)
    if m: sample.append(m.groups())
    elif not line.strip() and sample: finish(sample); sample = []
finish(sample)
print("samples", total)
print("-- callees"); [print("%6.2f %5d %s" % (100*c/total, c, f)) for f, c in direct.most_common(15)]
print("-- callers of Bindings::get"); [print("%6.2f %5d %s" % (100*c/total, c, f)) for f, c in callers_get.most_common(12)]
print("-- leaf addresses"); [print("%6.2f %5d %s" % (100*c/total, c, f)) for f, c in leaf.most_common(40)]
