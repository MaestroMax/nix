#VC: usage: syscalls.py TRACE ; counts system calls per new .drv from `strace -f -y -T` output, and prints one typical .drv in order
import collections, re, sys

line_pattern = re.compile(r"^(?:\d+ +)?(?:[\d.]+ )?(\w+)\((.*)\) *= (\S+).*?(?:<([\d.]+)>)?$")
classes = [
    (r"\.drv\.lock", "lock file"), (r"temproots", "temproots"), (r"gc\.lock", "gc.lock"),
    (r"db\.sqlite-wal", "db wal"), (r"db\.sqlite-shm", "db shm"), (r"db\.sqlite", "db main"),
    (r"/nix/store/[a-z0-9]{32}-[^\"/>]*\.drv", ".drv file"), (r"/nix/store[\">]", "store directory"),
]


#VC: which object a call touches, or None if it is not part of writing to the store
def classify(arguments):
    for pattern, name in classes:
        if re.search(pattern, arguments):
            return name


calls = []
for line in open(sys.argv[1], errors="replace"):
    match = line_pattern.match(line.rstrip())
    if match:
        name, arguments, result, seconds = match.groups()
        kind = classify(arguments)
        if kind:
            calls.append((name, kind, arguments, result, float(seconds or 0)))
creations = [i for i, c in enumerate(calls) if c[0] == "openat" and c[1] == ".drv file" and "O_EXCL" in c[2]]
count = len(creations)
totals, times = collections.Counter(), collections.Counter()
for name, kind, _, _, seconds in calls:
    totals[name, kind] += 1
    times[name, kind] += seconds
print(f"{count} .drv files; {sum(totals.values()) / count:.1f} store calls per file")
for (name, kind), total in sorted(totals.items(), key=lambda item: -times[item[0]]):
    print(f"{total / count:7.2f} per file  {1e6 * times[name, kind] / count:8.1f} us per file  {name:16} {kind}")
middle = count // 2
print("\none .drv, in order:")
#VC: a file's work starts at the first gc.lock call after the previous file's lock was closed
start = creations[middle - 1]
while not (calls[start][0] == "close" and calls[start][1] == "lock file"):
    start += 1
end = creations[middle]
while not (calls[end][0] == "close" and calls[end][1] == "lock file"):
    end += 1
for name, kind, arguments, result, seconds in calls[start + 1:end + 1]:
    short = re.sub(r"/[^\"<> ]*/nix/", "/nix/", arguments)
    print(f"  {1e6 * seconds:6.0f} us  {name}({short[:150]}) = {result[:12]}")
