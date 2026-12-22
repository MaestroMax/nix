#VC: usage: inclusive.py script.txt ; inclusive share of selected functions, and kernel callees below writeDerivation
import collections, re, sys
wanted = ["LocalStore::addToStoreFromDump", "Store::writeDerivation", "infoForDerivation", "LocalStore::addTempRoots", "PathLocks::lockPaths",
 "PathLocks::unlock", "nix::openLockFile", "nix::deletePath", "nix::restorePath", "nix::openNewFileForWrite", "CanonicalisingRestoreHooks", "nix::dumpPath",
 "nix::HashSink", "LocalStore::registerValidPaths", "LocalStore::addValidPath", "readDerivationCommon", "derivation::checkInvariants", "nix::checkInvariants", "nix::derivation::parse(", "LocalStore::isValidPathUncached",
 "SQLiteTxn::commit", "SQLiteStmt::Use", "nix::unparse", "derivation::unparse", "LocalStore::autoGC", "AutoCloseFD::close", "nix::writeFull", "requireStoreObjectAccessor","makeFixedOutputPathFromCA","hashDerivationModulo","masked::hashInput"]
inclusive, leaf_kernel, kernel_under = collections.Counter(), collections.Counter(), collections.Counter()
total = kernel = 0
def handle(stack):
    global total, kernel
    if not stack: return
    total += 1
    names = [s for s, d in stack]
    is_kernel = "kernel" in stack[0][1] or stack[0][1].startswith("[")
    kernel += is_kernel
    text = "\n".join(names)
    for w in wanted:
        if w in text: inclusive[w] += 1
    if "writeDerivation" in text:
        owner = next((n.split("(")[0] for n in names if "nix::" in n), "?")
        if is_kernel: 
            kernel_under["total"] += 1
            leaf_kernel[owner, names[0]] += 1
        inclusive["  writeDerivation, by nearest nix function: " + owner] += 1
stack = []
for line in open(sys.argv[1], errors="replace"):
    line = line.strip()
    if not line:
        handle(stack); stack = []
        continue
    m = re.match(r"([0-9a-f]+) (.*) \(([^()]*(?:\([^()]*\))?[^()]*)\)$", line)
    if m: stack.append((m.group(2), m.group(3)))
handle(stack)
print(f"samples {total}, kernel {100*kernel/total:.1f}%, kernel below writeDerivation {100*kernel_under['total']/total:.1f}%")
for n, c in inclusive.most_common(75): print(f"{100*c/total:6.2f}  {n}")
print("-- hottest kernel leaves below writeDerivation")
for (o, n), c in leaf_kernel.most_common(25): print(f"{100*c/total:6.2f}  {o} -> {n}")
