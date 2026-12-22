# Speed: SQLite work while instantiating

Target: `sqlite.cc`, and `registerValidPaths`, `addValidPath`, `queryPathInfo`, `isValidPath` in `local-store.cc`. nix commit ba515bd.
Status: idea 1 passes its model; no end-to-end timing yet.

## Upper bound
9.6% of the samples of one NixOS instantiation go through libsqlite3 (47,382 samples): commit 3.5%, inserts 3.4%, lookups 2.0%, begin 0.3%.

## What runs
5,815 paths are registered, each in its own transaction, with 138,975 statements in total. Per path: 12.3 lookups in `ValidPaths`,
7.4 inserts into `Refs`, 1.2 into `DerivationOutputs`, 1 into `ValidPaths`, 1 begin, 1 commit.
Most lookups only translate a path to its row id, which the process has already seen.

## Idea 1: remember row ids (`ideas/1-known-ids`)
A cache from path to row id, filled only after a commit. It is safe because ids are never reused after a commit (`autoincrement`), and the
foreign key check rejects an id whose row was deleted. After a rollback ids are reused, so an id must not be remembered before the commit.
`registration/` is a klaw model: two stores on one database, all histories of 3 events after 0, 1 or 2 fixed events, compared with the
documented rules. Three broken versions fail as expected (`registration/mutants.sh`).

## Found on the way
`addValidPath` puts a path into the path-info cache inside the transaction. If the registration is then refused, `isValidPath` still
answers true in that process while the database says no. `reproductions/stale_valid.cc` shows it; not a klaw result.

## Tools
- `count_statements.py WORK`: statements of one run, from nix's own SQL trace.
- `profile_database.py script.txt`: which nix function asks for the database work and what kind of work it is.
- `replay.py STORE`: the same registrations with other SQL, indexes, pragmas and batch sizes. A screening tool.
- `compare_writes.py STORE NAME=WORK ...`: only the store writes of the workload, on several builds.
