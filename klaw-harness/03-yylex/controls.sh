#!/usr/bin/env bash
#VC: negative controls: every mutated scanner must break the rule it is aimed at
cd "$(dirname "$0")"
run() { echo "== $1 / $2"; timeout 120 env LD_PRELOAD=$PWD/mutants/$1.so ./target/debug/nixklaw known "$2"; }
run quote-dollar indented
run carriage-return "quoted lines"
run dollar-curly quoted
run comment-distance documentation
run unstash paths
echo "== fixed scanner, strict about the two repaired rules"
timeout 400 env LD_PRELOAD=$PWD/mutants/fixed.so ./target/debug/nixklaw fixed
