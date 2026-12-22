#!/usr/bin/env python3
#VC: usage: profile_database.py script.txt    (written by profile/run.sh perf)
#VC: splits all samples that pass through libsqlite3 by the nix function that asked for the work and by the work itself
import collections, re, sys

askers = ["LocalStore::registerValidPaths", "LocalStore::isValidPathUncached", "LocalStore::queryPathInfoUncached",
          "LocalStore::queryPathInfoInternal", "LocalStore::LocalStore", "SQLite::~SQLite", "LocalStore::", "Cache", "SQLite"]
operations = ["SQLiteTxn::commit", "SQLiteTxn::SQLiteTxn", "SQLiteStmt::Use::exec", "SQLiteStmt::Use::next", "SQLiteStmt::Use::apply",
              "SQLiteStmt::Use::~Use", "SQLiteStmt::Use::Use", "SQLite::~SQLite", "SQLiteStmt::create", "SQLite::exec", "SQLiteStmt::~SQLiteStmt"]
total, inside = 0, 0
by_asker, by_operation, by_leaf, by_part = (collections.Counter() for _ in range(4))


#VC: the first name of `names` that occurs in the call stack
def first(names, stack):
    return next((name for name in names if name in stack), "other")


#VC: count one sample
def count(lines):
    global total, inside
    if not lines:
        return
    total += 1
    stack = "".join(lines)
    if "libsqlite3" not in stack:
        return
    inside += 1
    operation, asker = first(operations, stack), first(askers, stack)
    by_operation[operation] += 1
    by_asker[asker, operation] += 1
    leaf = re.sub(r"^\s*[0-9a-f]+\s+", "", lines[0]).strip()
    by_leaf[operation, re.sub(r"\+0x[0-9a-f]+", "", leaf)] += 1
    calls = [part for part in ("pwrite", "pread", "fcntl", "fsync", "fdatasync", "ftruncate", "mmap", "fstat", "unlink", "malloc", "free") if re.search(rf"\b_*(libc_)?{part}(64)?\b", stack)]
    by_part[operation, calls[0] if calls else ("kernel" if "[kernel" in stack else "sqlite code")] += 1


lines = []
for line in open(sys.argv[1], errors="replace"):
    if line.strip():
        lines.append(line)
    else:
        count(lines)
        lines = []
count(lines)
print(f"samples {total}, through libsqlite3 {inside} = {100 * inside / total:.2f}%")
for title, counter, limit in (("operation", by_operation, 12), ("asked by", by_asker, 16), ("kind of work", by_part, 24), ("innermost function", by_leaf, 30)):
    print(f"\n{title}")
    for key, value in counter.most_common(limit):
        print(f"{100 * value / total:6.2f}%  {key if isinstance(key, str) else '  <-  '.join(reversed(key))}")
