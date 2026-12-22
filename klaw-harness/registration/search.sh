#!/usr/bin/env bash
#VC: usage: search.sh <mode> <depth> [options...]; after each broken rule, search again with that rule marked as known
cd "$(dirname "${BASH_SOURCE[0]}")"
mode=$1 depth=$2; shift 2; known=${KNOWN:-}
for _ in 1 2 3 4 5 6 7 8; do
  output=$(timeout "${LIMIT:-60}" ../kx env ${PRELOAD:+LD_PRELOAD=$PRELOAD} ./target/debug/nixklaw "$mode" "$depth" "known=$known" "$@" 2>"${ERRORS:-/dev/null}")
  status=$?
  echo "$mode $depth $* known=[$known] status $status"; echo "$output"
  [ $status = 1 ] || break
  rule=$(sed -n 's/^FAIL \([A-Za-z]*\) broken after.*/\1/p' <<<"$output")
  [ -n "$rule" ] || break
  known=$known${known:+,}$rule
done
