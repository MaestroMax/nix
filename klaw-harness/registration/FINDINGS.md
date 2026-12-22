# Findings: path registration and the database layer

Line numbers are for commit ba515bd. "klaw" means a counterexample from this model; "separate" means a program in `reproductions/`.

1. klaw: `registerValidPaths` never reports a cycle (local-store.cc:1035). The variant is not const, so `auto &` is a better match than
   `const Cycle<StorePath> &` and the success branch runs. One batch {a refers to b, b refers to a} is committed. Builds have their own check.
   `nix-store --load-db` accepts such input with exit status 0, and every later `nix-store --gc` stops with an error (`cycle_from_outside.sh`).
2. klaw: with that repaired, registering a valid path again can still close a cycle, because the check does not look at older edges.
3. klaw: a failed registration leaves the path "valid" in the memory of the store object (local-store.cc:774 writes the cache before the commit).
   A second `addToStore` in the same process then returns success without registering anything (`small_cases failed-add-then-retry`).
4. klaw: `addSignatures` and re-registration do not refresh that cache, so the same store object keeps giving the old answer.
5. separate: `nix-store --verify` unregisters paths that another process adds at the same time (local-store.cc:1548-1575 lists the directory
   first and reads the database afterwards). The files stay, and the adding process reports success (`verify_race.py`; its control loses nothing).
6. klaw and separate: `verifyStore` stops with "FOREIGN KEY constraint failed" when a missing path is used by another missing path that a present
   path still uses (local-store.cc:1599-1607, `verify_missing_chain.sh`). `--repair` stops as well.
7. separate: opening the same database twice in one process drops all locks on `db.sqlite-shm` (sqlite.cc:79 opens that file and closes it again).
   Another process can then write at the same time and lose its row (`shared_memory_locks.cc`), or our process dies with SIGBUS (`shared_memory_later.cc`).
   Shown with the `SQLite` class, not with a nix command.
8. klaw and separate: `addSignatures` on a path that is not valid follows a null pointer (local-store.cc:1649-1651).
9. separate: a failed `addToStore` with repair replaces good contents with bad ones and leaves the path valid (`small_cases failed-repair`).
10. separate: extra bytes after the archive are hashed but not stored, so `addToStoreFromDump` registers a path whose contents do not match
    its hash (`small_cases archive-with-extra-bytes`).
11. klaw: `registerDrvOutputUnchecked` reads and then inserts without a transaction, so two connections can store two rows for one output
    (local-store.cc:680-707, experimental feature ca-derivations).

Open question, not counted as a bug: registering a path again keeps the old references as well as the new ones (`./search.sh graph 2 strict`).

## What passed
KNOWN is CacheKnowsValidity,CacheKnowsReferences,CacheKnowsContent,CacheKnowsSignatures,NoCycles.
- `graph 3 known=KNOWN`, in four parts: about 97,000 histories. Everything except the marked rules held; "rejected: cycle" is unreachable (finding 1).
- `faults 3 known=KNOWN`: 6,197 histories with busy, disk full, or disk full plus automatic rollback at every sqlite call of an operation.
- `intruder 2 known=KNOWN,SignatureOnVanishedPathIsAnError`: 2,458 histories with a second connection acting between any two sqlite calls.
- `two 3 known=KNOWN`, in two parts: about 12,800 histories of two connections taking turns.

## Controls
`../restore-mutants.sh mutants`, then `../mutant.sh src/libstore/local-store.cc mutants/NAME.cc NAME.so` (sqlite.cc for commit_instead_of_rollback).
The copies leave out the static registration of the store type, which would otherwise happen twice.
- commit_instead_of_rollback and early_commit: AllOrNothing fails. self_reference_counts: AcceptsWhatIsAllowed fails.
- fixed repairs findings 1, 3 and 4: `graph 2 known=NoCyclesWithOlderEdges` passes with every goal reached (2,089 histories).

Not checked: crashes or power loss, real threads, schema upgrades, read-only and overlay stores, garbage collection, repairing through a builder.
