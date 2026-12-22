# Findings: path registration and the database layer

Work in progress. Line numbers are for commit ba515bd. "klaw" means a counterexample from this model; "separate" means a program in `reproductions/`.

1. klaw: `registerValidPaths` never reports a cycle (local-store.cc:1035). The variant is not const, so `auto &` is a better match than
   `const Cycle<StorePath> &` and the success branch runs. One batch {a refers to b, b refers to a} is committed. Builds have their own check.
2. klaw: a failed registration leaves the path "valid" in the memory of the store object (local-store.cc:774 writes the cache before the commit).
   A second `addToStore` in the same process then returns success without registering anything (`small_cases failed-add-then-retry`).
3. klaw: `addSignatures` and re-registration do not refresh that cache, so the same store object keeps giving the old answer.
4. klaw and separate: `verifyStore` stops with "FOREIGN KEY constraint failed" when a missing path is used by another missing path that a present
   path still uses (local-store.cc:1599-1607, `verify_missing_chain.sh`). `--repair` stops as well.
5. klaw and separate: `addSignatures` on a path that is not valid follows a null pointer (local-store.cc:1649-1651).
6. klaw: `registerDrvOutputUnchecked` reads and then inserts without a transaction, so two connections can store two rows for one output
   (local-store.cc:680-707, experimental feature ca-derivations).
7. separate: opening the same database twice in one process drops all locks on `db.sqlite-shm` (sqlite.cc:79 opens that file and closes it again).
   Another process can then write at the same time and lose its row (`shared_memory_locks.cc`), or our process dies with SIGBUS (`shared_memory_later.cc`).
8. separate: a failed `addToStore` with repair replaces good contents with bad ones and leaves the path valid (`small_cases failed-repair`).
9. separate: extra bytes after the archive are hashed but not stored, so `addToStoreFromDump` registers a path whose contents do not match
   its hash (`small_cases archive-with-extra-bytes`).

Run `./search.sh graph 2`, `./search.sh verify 7`, `./search.sh realisations 1`; the options are described in `src/main.rs` above `main`.
Mutants are patches: `../restore-mutants.sh mutants`, then `../mutant.sh src/libstore/local-store.cc mutants/fixed.cc fixed.so`.
