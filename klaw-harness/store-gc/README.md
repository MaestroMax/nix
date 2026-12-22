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
| check | where | history | result |
|---|---|---|---|
| two-stores-one-process | gc.cc:63-66 | two LocalStore objects in one process each add a path; collect | the first object's temporary roots file is unlinked, so its paths are deleted |
| stale-negative-cache | gc.cc:236, store-api.cc:540 | A looks up `leaf` (missing); another process adds and roots it; A collects | the rooted path is deleted |
| stale-positive-cache | local-store.cc:1307, store-api.cc:540 | A looks up `leaf` (valid); another process collects; A adds `leaf` | the add returns, but the path does not exist |
| stale-link-race | gc.cc:267-268 | the collector finds a dead indirect root; A recreates that root; the collector unlinks it | the next collection deletes a rooted path |
| reused-process-id-race | gc.cc:210-211 | the collector finds a dead process's roots file; a new process with that id creates its own; the collector unlinks it | later collections ignore the new process's roots |
| floating-keep-outputs | gc.cc:719 | `keep-outputs`, and a floating content-addressed derivation as root (experimental) | its output is deleted or kept, depending on directory order |
| internal-bug-message | gc.cc:730-766 | a temporary root arrives for a path already queued for deletion | nothing is lost, but nix prints `BUG: cannot delete path` for its references |

The cache problems need a process that opens the store directly: nix-daemon turns this cache off (`races.sh cached-lookup daemon` keeps the path).
No sequence of nix commands that triggers them was found, only API calls.
The two races need another process to act between a log message and the unlink on the next line.

## Separate reproductions (not klaw results), in `reproductions/`
| script | where | result | what is injected |
|---|---|---|---|
| `root_server_crash.sh` | gc.cc:469-517 | any local user can abort a running collection by connecting to its socket and leaving, after about 100 connections | the collection is kept running with nix's test hook |
| `verify_deadlock.sh` | local-store.cc:1446, 1498, 1164 | `nix-store --verify --check-contents --repair` hangs for ever with `min-free` set and a full disk, and ignores SIGTERM | free space, with nix's test hook |
| `two_stores.sh` | gc.cc:63-66 | `nix eval --store local --eval-store local` fails with "path is not valid" after a collection during a build | nothing |
| `races.sh interrupted-acknowledgement` | gc.cc:136-138 | after Ctrl-C while waiting for the collector, later requests read the previous answer; a path ends up valid but missing on disk | the order, and the interrupt that `nix repl` survives |
| `races.sh acknowledged-then-recorded` | gc.cc:132-171 | a root that arrives at the end of one collection is missed by the next, and its path is deleted | the order |
| `races.sh temporary-link` | optimise-store.cc:240-281 | with `auto-optimise-store`, adding a path fails when a collection removes the `.tmp-link` file | the order |
| `lock_signal.sh` | pathlocks.cc:55-63, gc.cc:409 | after a stray SIGUSR1 the collector runs without gc.lock, which another process holds | the signal |
| `commit_order.sh` | local-store.cc:548, gc.cc:760 | files are unlinked before the commit that invalidates them is synced; after a power failure the path may be valid but missing | nothing; no power failure was tested |

The first three and `lock_signal.sh` behave the same in nix 2.34.6 (`NIX_BINARY=/path/to/nix SCRIPT`).
The crash happens because a client thread can finish before it is inserted into the map. Its entry then stays, the next client gets the same
descriptor number, the insert is refused, and destroying a running std::thread ends the process. `mutants/repaired-server.cc.patch` holds the
map's lock across both steps; with it, 236,000 connections do no harm.
Run controls with `two_stores.sh control`, `lock_signal.sh control` and `verify_deadlock.sh 0`.

## What passed, and the bounds
- Sequential histories: 12,212 up to 4 events from two directory orders (2 of 3 paths acted on), and 13,290 up to 5 events with one path.
- A root or an add during a collection, before the roots are read, before deletion, and at the first and second deletion: 415 to 838 histories each, up to 2 events, 3 paths.
- Interrupting a collection at each of its about 150 checks, then up to 2 more events: 12,747 and about 2,600 histories. The number varies a little with /proc.
- Keep settings: all 21,384 combinations of valid paths, roots, settings and order in a graph of 8 objects. `nix store delete`: all 3,150 in a graph of 4.

Negative controls: six mutated copies of gc.cc, each caught by the expected rule. `keep-settings` part 0 of 4 never sets `keep-outputs`,
so that control must run on part 2.

## Not checked
Real thread races in the root server, the local overlay store, the roots daemon, runtime roots from /proc, macOS and Windows, a real power failure,
several references per path in the history model, and how often the ordered races happen without help.
