# Evaluator allocation

Target: `allocValue`, `allocEnv`, `allocBytes`, `allocBindings`, thunk creation, list building.
Status: **in progress. No speedup has been measured yet.**

## Upper bound (own profile, 33,044 samples, `profile/run.sh perf`)
| part | share of samples |
|---|---|
| allocation outside collection | 6.3% |
| of which `allocBindings` / `allocValue` | 2.4% / 1.3% |
| of which calls and thread-local lookups that inlining could remove | about 1.3% |
| garbage collection (not this target) | 11.1% |

The rest of the 6.3% is page faults and refilling blocks. It only shrinks when less memory is allocated.

## What is allocated (one `--readonly-mode` run, 810 MB)
- Values: 13.9 million. 8.7 million are thunks, and about 38% of those are never evaluated.
- Free lists exist for values and one-variable environments, about 19.6 million objects. All other sizes, about 3.4 million objects
  of up to 256 bytes, go through `GC_MALLOC`. No attribute set uses a free list.
- `allocValue` calls `__tls_get_addr` twice for each value, because of a lazily initialised `thread_local` in a shared library.
- Constants, variables and `[ ]` already avoid thunks. `{ }` does not, but that is only 54,705 thunks (0.9 MB).
- `mapAttrs` allocates two values per attribute: 4.0 million values, 64 MB.
- Attribute set slots that are never filled, 16 bytes each: merges that copy (`ExprOpUpdate::eval`) 842,000, dynamic attributes
  with a `null` name 202,000, `removeAttrs` 170,000, `intersectAttrs` 125,000.
- The `Bindings` header is 24 bytes and blocks are multiples of 16, so 8 bytes are lost in every set.
- String bytes (43 MB) are allocated as memory that the collector clears and scans, although they hold no pointers (`StringData::alloc`).

## Candidate 1: `free-lists.patch`
One free list per thread for every size up to 256 bytes, used by values, environments, attribute sets, lists and contexts.
Reading the lists is one load (`initial-exec` thread-local storage) and needs no function call. Not timed yet.

## Checks
| check | unmodified | candidate 1 |
|---|---|---|
| `model`, depth 4, 39,577 histories, both cover goals reached | PASS | PASS |
| `threads` (separate program, not a klaw result), none dirty, none damaged | 1.68 million blocks | 11.2 million blocks |

Negative controls (`negative-controls.sh`), all rejected: link word not cleared and size rounded down (`NewMemoryIsZeroed`),
list not advanced (`LiveBlocksDoNotOverlap`), lists not visible to the collector (segmentation fault; the same file preloaded
without the mutation passes).

## Files
- `model`: `KLAW_WORK=... ../../kx cargo run -- 4`. Rules: new memory is zero, live blocks do not overlap and keep their contents, alignment.
- `threads.cc`, `build-threads.sh`: allocation, collection and exit in several threads.
- `count-allocations.patch`: the temporary counters behind the numbers above; prints them with `NIX_SHOW_STATS=1`.
- `allocation-share.py SCRIPT`: splits `perf script` output into collection, allocation and the rest.
- `free-lists.patch`: candidate 1, for `git apply` on `ba515bd`.
- `negative-controls.sh`: `KLAW_WORK=<candidate build> ./negative-controls.sh <checkout with the patch>`.
