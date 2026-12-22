# derivation-goals: which outputs get built, and how derivations are resolved

Two klaw models of `derivation-goal.cc`, `derivation-trampoline-goal.cc`, `derivation-resolution-goal.cc` and `tryResolve`.

- `goals`: writes small graphs of two or three derivations (input-addressed, fixed, floating, impure, dynamic; one or two outputs) to a
  real local store, runs real builds and compares results, build log and store contents with an oracle in Rust.
- `resolve`: calls `tryResolve` on small derivations and compares with the same derivation written by hand with realised paths.

## Run
    (cd goals && ../../kx cargo build); (cd resolve && ../../kx cargo build)
    ./shards.sh 4 150 normal 2 2 "" 012345
    for kind in 0 1 2; do ./resolve/target/debug/nixklaw $kind & done; wait
    ./repro/run.sh

`shards.sh COUNT LIMIT SCOPE NODES STEPS FLAGS KINDS`. Scopes: `normal`, `failing`, `check`, `repair`. Flags: `e` separate evaluation
store, `r` reversed names (another wake-up order), `k` keep-going, `n` no `ca-derivations`. Kinds: 0 input-addressed, 1 fixed,
2 floating, 3 impure, 4 dynamic input-addressed, 5 dynamic floating. With three steps the second one is always a deletion.

## Mutants
`../restore-mutants.sh .`, then for example
`../mutant.sh src/libstore/build/derivation-goal.cc mutants/goal_leaks_outputs.cc /tmp/m.so` and `MUTANT=/tmp/m.so ./shards.sh 4 60 normal 2 3 "" 02`.
`unmodified` must pass; every `goal_*` and `resolve_*` must fail. `fix_*` are candidate fixes, not mutants.

## Findings (reproduce with `repro/run.sh`)
1. `derivation-building-goal.cc:1372`: with `ca-derivations`, `--repair` reports success and leaves a corrupted output, also for plain
   input-addressed derivations. `fix_repair_status` makes the repair scope pass.
2. `derivation-goal.cc:343`: `--repair` of one output fails if another output of the derivation has no build trace entry.
3. `derivation-goal.cc:143`: `--rebuild` always fails for floating or deferred derivations with inputs, because build trace entries exist
   only for the resolved derivation.
4. `derivation-trampoline-goal.cc:85`: `--rebuild` and `--repair` fail when the derivation is only in a separate evaluation store.
5. `derivation-trampoline-goal.cc:90` and `:118`: the evaluation store is not passed on, so dynamic derivations fail with one.
   `fix_trampoline_eval_store` makes the build work.
6. One build can run an impure derivation twice when the second request comes late, so its dependants see different results.
   The manual does not say whether this is allowed.
7. An error that is not a failed build (such as `--rebuild` of something never built) stops all other work despite `--keep-going`.

## Results
84,223 histories pass in ten scopes with the final rules (bounds, not a proof):

| Scope | Histories |
|---|---|
| `normal 2 2 ""`, all kinds | 14,979 |
| `normal 2 3 ""`, all kinds, deletion in the middle | 38,562 |
| `normal 3 1 ""` and `normal 3 1 r`, all kinds | 8,604 each |
| `normal 2 2 e`, kinds 0123 | 5,157 |
| `failing 2 1 ""` and `failing 2 1 k`, all kinds | 2,976 each |
| `repair 2 3 n`, `normal 2 2 n`, `check 2 2 n`, kinds 01 | 1,055, 981, 329 |

`resolve` passes on 65,376 states for each of three kinds of derivation. These scopes fail because of findings 1, 3 and 5:
`repair 2 3 "" 01`, `check 2 2 "" 012`, `normal 2 1 e 45`. Findings 2, 4, 6 and 7 come from `repro/run.sh`, not from klaw.

Controls: `unmodified` passes; the five `goal_*` and three `resolve_*` mutants fail. `goal_building_not_merged` aborts instead of breaking a rule.
With `fix_trampoline_eval_store`, `normal 2 1 e 45` still fails `StoreMatchesOracle`, because the harness looks outputs up in the evaluation store only.
