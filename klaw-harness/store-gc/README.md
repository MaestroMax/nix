# Store garbage collector (src/libstore/gc.cc and local-store.cc)

`./check.sh` builds two klaw models and runs every check and negative control. It prints `as-expected` or `UNEXPECTED` for each.

- `model/`: histories of two long-lived processes (A, B) and short-lived ones (NewProcess) on a real local store in /dev/shm.
  Paths: `top` refers to `middle`, which refers to `leaf`. Each party has its own simulated process id, because temporary roots files are named after it.
  The collector's own messages are used as fixed points at which another process acts, so every run is repeatable.
- `policy-model/`: one collection from every small starting state, for `keep-outputs`, `keep-derivations` and `nix store delete`.

## Rules, written before the search
1. A path reachable from a permanent root, or from a temporary root given before the path's deletion began, stays valid, on disk and undamaged.
   (`addTempRoot` and `addPermRoot` in store-api.hh; the comments in `collectGarbage`.)
2. A path whose deletion has begun is acknowledged to a client only when the deletion is finished.
3. After `addToStore` returns, the path is valid. (`store-api.hh`: `addTempRoot`, then `isValidPath`, then `addToStore`.)
4. No valid path has an invalid reference, and every valid path is on disk, also after an interrupted or size-limited collection.
5. A full collection deletes everything else. A crashed process does not keep its temporary roots.
6. The keep settings and `nix store delete` behave as their manual text says.

## Counterexamples from klaw in the unmodified collector
| check | history | result |
|---|---|---|
| stale-negative-cache | A looks up `leaf` (missing); another process adds and roots it; A collects | the rooted path is deleted |
| stale-positive-cache | A looks up `leaf` (valid); another process collects; A adds `leaf` | the add returns, but the path does not exist |
| two-stores-one-process | two LocalStore objects in one process each add a path; collect | the first object's temporary roots are ignored |
| stale-link-race | the collector finds a dead indirect root; A recreates that root; the collector unlinks it | the next collection deletes a rooted path |
| reused-process-id-race | the collector finds a dead process's roots file; a new process with that id creates its own; the collector unlinks it | the new process's roots are ignored |
| floating-keep-outputs | `keep-outputs` with a floating content-addressed derivation as root | its output is deleted or kept, depending on directory order |
| internal-bug-message | a temporary root arrives for a path already queued for deletion | nothing is lost, but nix prints `BUG: cannot delete path` |
