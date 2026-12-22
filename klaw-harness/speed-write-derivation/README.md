# Writing .drv files into the store

Target: `Store::writeDerivation`, `LocalStore::addToStoreFromDump`, `openNewFileForWrite`. Workload: `profile/run.sh`, 5,060 new `.drv` files.
Status: in progress. The candidate change is not measured yet.

## Result 1: the 6% in `openNewFileForWrite` came from the test machine, not from nix
ext4 **without a journal** refuses to reuse inodes deleted in the last 60 s (360 s if not yet written out).
It checks them one by one for every new file: `recently_deleted` in
[fs/ext4/ialloc.c](https://github.com/torvalds/linux/blob/v6.18/fs/ext4/ialloc.c), enabled only when `s_journal == NULL`.
The cloud VMs have no journal (`/proc/fs/jbd2` is empty). Deleting old stores shortly before a run therefore slows the next run.

Share of all samples, same nix build, ext4 image without journal:

| run | openNewFileForWrite | kernel |
|---|---|---|
| new file system | 0.47% | 14.2% |
| 2 s after deleting the previous store | 5.49% | 19.0% |
| `profile/rank.txt`, for comparison | 6.01% | 18.9% |

`inode-reuse.c`, time to create one file after deleting 8,000 others: no journal 290 us (9 us before), journal 8 us, tmpfs 3 us.
nix's own lock files do not cause this: an inode deleted within the same second is reused.

**For every timing in this harness: do not delete stores within 6 minutes before a run.**

## Result 2: system calls per .drv file
About 91 calls on the store and its database, 49 of them on the database (34.6 writes to its log, 13.5 lock calls).
Repeated or avoidable in the file part:
- The temporary root is written twice: by `writeDerivation` and by `addToStoreFromDump` (2 x flock, write, flock).
- The file just written is read back three times: NAR hash, `optimisePath` (only with `auto-optimise-store`), and parsing in `addValidPath`.
- `deletePath` opens and closes the store directory to find that nothing is there.
- Validity is queried three times; only the query under the lock is needed for correctness.

## Files
- `syscalls.py TRACE`: counts from `strace -f -y -T`, plus one file's calls in order.
- `inclusive.py SCRIPT`: inclusive shares from `perf script` output.
- `inode-reuse.c`: file system part alone.
- `batch.cc`: registration of a finished store with different transaction sizes.
