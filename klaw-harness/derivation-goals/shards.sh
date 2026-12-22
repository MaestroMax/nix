#!/usr/bin/env bash
#VC: shards.sh COUNT LIMIT SCOPE NODES STEPS FLAGS KINDS : split one scope over COUNT processes and print a summary
#VC: set MUTANT to a shared object built by ../mutant.sh to run it against changed code
set -u
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
count=$1 limit=$2; shift 2
logs=$(mktemp -d); trap 'rm -rf "$logs"' EXIT
for shard in $(seq 0 $((count - 1))); do
  ( timeout "$limit" env ${MUTANT:+LD_PRELOAD=$MUTANT} "$here/goals/target/debug/nixklaw" "$1" "$2" "$3" "$4" "$5" "$shard/$count" > "$logs/$shard" 2>&1
    echo "exit $?" >> "$logs/$shard" ) &
done
wait
echo "== $*"
cat "$logs"/* | grep -E "^PASS|^FAIL|^exit" | sed -E 's/distinct: ([0-9]+).*/\1/' |
  awk '/^PASS/ {histories += $NF; passed++; next} /^exit 0/ {next} {print} END {print passed + 0, "shards passed,", histories + 0, "histories"}'
