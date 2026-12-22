# Per-path lock files

Target: `openLockFile`, `PathLocks::lockPaths`, `PathLocks::unlock`, `deleteLockFile`. Status: in progress, nothing is measured yet.

Run `../restore-mutants.sh .`, then `./build.sh`.
- `lock-cycle.c DIRECTORY`: time of each system call in one lock and unlock.
- `add-texts.py STORES_DIRECTORY`: the store part alone, for each variant in `mutants`.
- `mutants/extend_marker`: marks a deleted lock file with `ftruncate(fd, 1)` instead of writing one byte.
  Nix 1.0, 1.11, 2.0, 2.3, 2.18.0, 2.24.0 and 2.34.6 all test for a size other than 0.
- `mutants/*_unsafe`: break mutual exclusion on purpose. They only show the most that could be saved. Never use them.
