# Findings so far

Work in progress, last updated 2026-12-22 09:00 UTC. nix commit ba515bd, compared with release 2.34.6. No nix source was changed.
"Reproduced" means run again separately from the agent that reported it. Upstream issues were not searched thoroughly.

## Reproduced

All of these also happen in 2.34.6 unless noted. The path-lock programs were built against this commit only; `failed_unlink.sh` was run with 2.34.6 only.

| Where | Problem | Smallest input |
|---|---|---|
| `libexpr/include/nix/expr/parser-state.hh:271` | Merging two attribute sets reads the wrong source for `inherit (source) a b;` with two or more names: segfault, or silently a wrong value | `{ x = { inherit ({ p = 1; }) p; }; x = { inherit ({ r = 3; s = 4; }) r s; }; }`, `verification/parser.py` |
| `libstore/gc.cc:105` | Two threads that protect store paths share one file descriptor, so the first to finish releases the lock for both. Garbage collection can then delete a path that a running process has just protected (threads were paused to force the order) | `pathlocks/reproductions/shared_guard.cc`, `one` is the control, `two` fails |
| `libstore/pathlocks.cc:32` | When the marker cannot be written to a lock file (full disk), two processes hold the same path lock; nothing injected | `pathlocks/reproductions/full_disk.sh full` |
| `libstore/gc.cc:567` | Garbage collection can delete a temporary directory whose creator already holds its lock (order forced) | `pathlocks/reproductions/temporary_directory.cc collector` |
| `libstore/local-store.cc:1406` | Without free file descriptors, `createTempDirInStore` creates directories forever: 56,000 in 2 s | `temporary_directory.cc descriptors` |
| `nix/build-remote/build-remote.cc:309` | The 15 minute limit on waiting for the upload lock never works: the alarm fires, but the wait restarts (checked with a copy of these lines and 1 s) | `pathlocks/reproductions/upload_timeout.cc` |
| `libexpr/eval.cc:1451` | Building an error message evaluates `${...}` names again: exponential time, or a hang instead of "max-call-depth exceeded". Commit 8c4d12e added more cases, so 2.34.6 is only partly affected | `let f = n: { }.${f n}; in f 0` |
| `libstore/build/derivation-builder-impl.cc:543` | A floating content-addressed build waits forever for a lock held by its own process (needs `ca-derivations`, `-j2`) | `verification/path-locks.py` |
| `libstore/unix/pathlocks.cc:90` | Endless loop that ignores SIGINT and SIGTERM when the lock file is not empty. nix leaves such a file itself when it may not delete its lock file (`pathlocks/reproductions/failed_unlink.sh`) | `nix-env -p ./flake --delete-generations old` beside a `flake.lock` |
| `libstore/unix/pathlocks.cc:100` | The result of a blocking `lockFile` is ignored, so a stray SIGUSR1 continues without the lock | `verification/path-locks.py` |
| `libexpr/eval.cc:514`, `:583`, `primops.cc:5322` | The `builtins` table is allocated with 128 slots and `push_back` has no check. A plugin brought it to 129, and later 318, entries without an error, so the extra ones lie past the allocation. No crash seen when repeating it; the agent reported a segfault with 138 extra. Tested on this commit only | `verification/builtins-overflow-plugin.cc` with 11 builtins and `--impure` |
| `libexpr/eval.cc:756`, `:703` | `--debugger` segfaults when a `with` subject is evaluated but not a set | `with 1; builtins.break 0` |
| `libexpr/eval.cc:958` | `--debugger` uses the wrong scope after an undefined variable: wrong value or segfault | `with { }; let p = 11; in nosuchname`, then `p` |
| `libexpr/eval.cc:748` | `--debugger` lets `with` shadow `let`, so it shows a value the program does not use | `verification/debugger.py` |
| `libexpr/eval-error.cc:49` | Each caught `assert` failure leaves a debug trace behind, about 580 bytes | 300,000 times `tryEval (assert false; 0)` |
| `libcmd/repl.cc:623` | `:doc { }.foo or 1` aborts the repl | as shown |
| `libexpr/eval.cc:1543` | `:doc { }.a.b or 1` treats the default as the set that contains `b` | as shown |
| `libexpr/lexer.l:345` | A NUL between tokens silently ends the file | `1 <NUL> garbage` |
| `libexpr/lexer.l:58` | Backslash and NUL gets a NUL into a string and into the `.drv` | `"a\<NUL>b"` |
| `libexpr/lexer.l:209` | Indented strings are not un-indented in files with CRLF line endings | `verification/lexer.py` |
| `libexpr/include/nix/expr/parser-state.hh:377` | In an indented string, spaces right after an escaped newline are dropped | line `a''\n    b` |
| `libexpr/lexer.l:297`, `:308` | Wrong error column when a path ends the file | `{ a = ./foo` |
| `libexpr/lexer.l:170` | Subnormal float literals are rejected; may be intended | `1.0e-310` |
| `nix/nix-build/nix-build.cc:336` | `nix-shell --arg inNixShell false` is ignored and the argument appears twice | as shown |
| `libexpr/primops.cc:233` | Importing a `.drv` with an output named `outputs` fails | `outputs = [ "out" "outputs" ]` |
| `libexpr/eval.cc:1675` | C API: inserting a name twice succeeds, but calling `{ a }: a` with that set aborts the process; the header does not forbid it (tested on this commit only) | `04-callfunction/capi/duplicate_attribute.c` |
| `libexpr/eval.cc:2254` | A call-depth overflow is remembered in shared values: something that works alone fails for the rest of the process if a deep caller needed it first. `nix flake check --keep-going` reports a healthy package as broken | `verification/calls.sh 09-exprcall/flake` |
| `libexpr/eval-inline.hh:112` | "stack overflow; max-call-depth exceeded" instead of "infinite recursion encountered" for delayed calls | `let l = map (i: builtins.head l) [ 1 ]; in builtins.head l` |
| `libexpr/print.cc:334` | Empty sets print as `«repeated»` in `nix eval`; an existing test forbids this for the older printer | `[ { } { } ]` |
| `libexpr/eval.cc:1379` | A function from a dynamic attribute takes the name of the latest one, so errors name the wrong function | see 10-exprattrs |
| `libexpr/eval.cc:1335` | `__overrides`: `b = a` gives the old value, `b = a + 0` the new one; undocumented legacy feature | see 10-exprattrs |

Speed, reproduced: lexing long runs without spaces is quadratic (20,000 terms of `1+1+1...`: 5.5 s, against 0.05 s with spaces);
many dynamic attributes in one set are slow (16,000: 1.1 s, against 0.03 s); lookups of missing names stay in the symbol table
(one million: about 45 MB). None matters much for the profiled NixOS run.

## Reported by an agent, not reproduced yet

- `--debugger` stops on names that are never needed (`eval.cc:1480`).
- Signed overflow in `lexer-helpers.cc:24`; position table past 4 GiB in `pos-table.hh:98`; `string_char` grammar in the manual.
- `BindingsBuilder::alloc` lacks the capacity check that `insert` has (`attr-set.cc:28`); no caller in nix reaches it.
- `ChunkedVector::add` counts an element before constructing it (`chunked-vector.hh:113`); harmless today.
- Branchless search in `Bindings::get`: estimated 0.3% of the run.

## State of each part

The evaluator harnesses first created `EvalState` where the garbage collector could not see it (a mistake in `template-eval`).
After the fix, 01, 02, 03, 04, 05, 09 and 10 were run again and passed with the same number of states.

| Directory | Target | State |
|---|---|---|
| 01 to 10 | parse, ExprVar, yylex, callFunction, ExprSelect, SymbolTable, Bindings::iterator, Bindings::get, ExprCall, ExprAttrs | finished; core behaviour passed its models |
| 11 | derivationStrict | in progress; code is unreviewed and nothing in it is a result |
| remote | path locks | finished |
| remote | 9 other bug targets and 10 speed targets | in progress; some finished results are not published here yet |

## Using the saved directories

Run `../kx cargo run` inside a directory after `bootstrap.sh`. Mutated nix sources are stored as patches: `./restore-mutants.sh 05-exprselect`
rebuilds them. Generated inputs, logs and binaries were left out. Some helper scripts in 01, 03, 04, 08 and 10 still contain the
scratch path of the first machine and need `S` or `KLAW_WORK` adjusted. The `verification` scripts take a work directory and two nix binaries.
