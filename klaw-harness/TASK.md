# Task brief for the agents

You are working on one part of nix (the C++ package manager) on your own machine. This is defensive and performance work on the
user's own fork of an open source project. Your prompt names the target.

## Everyone
1. Read `klaw-harness/README.md` completely. Its method and code style are required.
2. Start `klaw-harness/bootstrap.sh` in the background (5 to 8 minutes) and read the source meanwhile.
3. Do not push, open issues or pull requests, or post anything anywhere. Leave your work on your machine.
4. "Nothing found" and "not worth it" are fine results. Do not inflate severity or gains.
5. When finished, send the session that started you one final report, under 500 words. It sees nothing else.

## Bug agents
- Do not change nix sources except in mutated copies.
- Write down the rules before looking for bugs. The rules in your prompt are starting points only.
- Where klaw cannot reach something (signals, blocking waits, real threads, crashes at a bad moment), write a small separate C++ or
  Python reproduction and label it as not a klaw result.
- Report: rules checked and bounds (histories or states, depth, cover goals reached); the negative control and which rule failed;
  findings, each with file and line, severity, evidence type (klaw counterexample / separate reproduction / by reading only),
  minimal input or program, actual versus expected behaviour, whether it can happen in real use, and confidence; what was not checked.

## Speed agents
- Before writing code, state the most your target could save. A function with 2% of the samples cannot save more than 2%.
  Take a new profile on your own machine with `profile/run.sh perf`; the VM has no hardware counters, so 0.1% is about 35 samples.
- Make the change in a second checkout, so both builds exist side by side:
  `git worktree add --detach /home/user/nix-candidate HEAD`, edit there, then
  `KLAW_WORK=/home/user/klaw-candidate /home/user/nix-candidate/klaw-harness/bootstrap.sh`. Re-run it after each edit; rebuilds are incremental.
- Measure with `klaw-harness/profile/compare.py /home/user/klaw-work /home/user/klaw-candidate --mode evaluate|full --pairs 10`.
  Use `full` when store writes matter. Run nothing else at the same time. First compare the baseline with itself to learn the noise: identical
  builds have shown differences of several percent on a busy machine.
  Each run leaves a store directory under the work directory, so watch free disk space.
  A change counts only if its 95% interval excludes zero and is outside that noise. Do not compare seconds with other machines.
- The tool checks that both builds give the same derivation. Also run the unit tests for the code you changed
  (`meson configure -Dunit-tests=true` in a build directory). Data structure changes should also pass a klaw model against the old behaviour.
- Never trade away safety: no weaker locking, fsync, transaction, hashing or validation. If the gain needs that, report it as an option
  with the risk and do not count it.
- Try at most three ideas, largest expected gain first. Report memory use too if it changes (`NIX_SHOW_STATS=1`).
- Report: the upper bound; each idea with its measured change and interval, including the ones that failed; correctness checks run;
  the diff of the best change if it is under 80 lines, otherwise a precise description; risks; what was not checked.
