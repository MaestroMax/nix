# klaw-harness: checking nix's C++ with klaw through cxx

[klaw](https://klaw.kixel.me/) is an explicit-state model checker for Rust. It cannot read C++. Here a klaw model calls the
real compiled nix function through [cxx](https://cxx.rs/) at each step and compares the result with an independent oracle in Rust.
A pass means "no mismatch within these small bounds". It is not a proof, and klaw does not see undefined behaviour or thread races.

## Setup
`./bootstrap.sh` builds a shell from the pinned nixpkgs and then nix with symbols, in `$KLAW_WORK` (default `/home/user/klaw-work`).
It takes about 8 minutes on 4 cores, so run it in the background. It only needs releases.nixos.org and cache.nixos.org.
`nix develop` on the flake itself needs GitHub archives and may fail in a cloud session; that is expected, and not needed.

## Tools
- `kx CMD...` runs CMD in the build shell. Use it for every compile: `cd template && ../kx cargo run`.
- `template`: attribute-set containers through headers. State search with `klaw::checker`.
- `template-eval`: a real EvalState on the dummy store, `evaluate(source) -> Result<String>`.
- `template-store`: real PathLocks and a real local store on /dev/shm. Bounded histories with `klaw::history`, for state that cannot be cloned.
- Copy a template to a new directory next to it and work there.
- `profile/run.sh time` runs the workload once (a small NixOS system, about 10 s). `profile/run.sh perf` profiles it and prints a ranking.
- `profile/compare.py BASELINE_WORK CANDIDATE_WORK` compares two builds in alternation and checks that they agree.
- `profile/rank.txt` is the ranking from the first run: 35,076 samples of cpu-clock at 2999 Hz, no hardware counters.
  Self %, self plus non-nix callees %, inclusive %. Built with -O3, frame pointers and no LTO; release packages use LTO.
- klaw's API documentation is in its source: `~/.cargo/registry/src/*/klaw-0.6.0/src/`, with `examples/history.rs`.
  Trust that source over the guide on GitHub, which describes a newer version (for example `History` cover closures take two arguments in 0.6.0).

## Negative controls (a pass without one means little)
- Header code: put a mutated copy at DIR/nix/expr/foo.hh and run with `NIX_MUTANT_INCLUDE=DIR`.
- .cc code: `./mutant.sh src/libstore/unix/pathlocks.cc mutated.cc mutant.so`, then
  `timeout 60 env LD_PRELOAD=$PWD/mutant.so ./target/debug/nixklaw`. Set LD_PRELOAD only through `env`, as shown.
- lexer.l and parser.y are in a static archive, so preloading does not reach them. Mutate the oracle instead and say so.

## Traps
- Boehm GC cannot see Rust memory. Keep klaw state as plain Rust data and rebuild C++ objects in each step.
- Run from `main`, not `#[test]`, and without `.parallel()` or `.threads()`: other threads are not registered with the GC.
- Mutants can loop forever or block on a lock: always use `timeout`.
- C++ `assert`, `unreachable()` and `panic()` abort the process. Print the input before the call so the crash can be reproduced.
- Replays must be deterministic: a new directory per replay, no clocks, no dependence on earlier replays.

## Method
1. Read the function and its callers' contracts. Write down the rules it should obey, with a source (manual, header comments, tests)
   before looking for bugs. The oracle comes from those rules, not from the C++.
2. Build a small finite model, under 60 s per run. Add `.cover(...)` for each tricky branch.
3. Check, then run at least one negative control and confirm that the expected rule fails.
4. For each counterexample decide: real bug, intended behaviour, or oracle mistake. Most are oracle mistakes.
   Reproduce real ones with `$KLAW_WORK/build/src/nix/nix` or a minimal C++ program. Check tests and git log for whether it is known.
5. Report problems found only by reading (undefined behaviour, races, error paths) separately, labelled as such.

Code style: descriptive names, no abbreviations, few comments, and comments and functions prefixed with `//VC:`.
