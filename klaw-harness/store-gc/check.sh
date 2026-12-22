#!/usr/bin/env bash
#VC: build both models, then run every bounded check and every negative control, at most four at a time; about five minutes
#VC: each line of output: name, expected result, actual result. Logs are in logs/.
cd "$(dirname "${BASH_SOURCE[0]}")"
HERE=$PWD
mkdir -p logs
../restore-mutants.sh mutants
( cd model && ../../kx cargo build ) 2>&1 | grep -E "^error|Finished"
( cd policy-model && ../../kx cargo build && rm -rf ../derivations && ./prepare.sh "$HERE/derivations" ) 2>&1 | grep -E "^error|Finished"
for mutant in mutants/*.cc; do
  ../mutant.sh src/libstore/gc.cc "$mutant" "${mutant%.cc}.so" || exit 1 &
  while [ "$(jobs -rp | wc -l)" -ge 3 ]; do sleep 0.2; done
done
wait

#VC: run one check: name, expected rule or PASS, model directory, mutant or -, arguments
one() {
  local name=$1 expected=$2 directory=$3 mutant=$4; shift 4
  [ "$mutant" = - ] && mutant= || mutant=$HERE/mutants/$mutant.so
  LIMIT=170 MUTANT=$mutant "$directory/run.sh" "$@" > "logs/$name" 2>&1
  local actual
  actual=$(grep -oE "^PASS|^FAIL in [0-9.]+ s [A-Za-z]+" "logs/$name" | sed -E 's/^FAIL in [0-9.]+ s //')
  [ "$actual" = "$expected" ] && verdict=as-expected || verdict=UNEXPECTED
  printf '%-12s %-24s %-28s %s  %s\n' "$verdict" "$name" "${actual:-TIMEOUT}" "$(grep -oE 'distinct: [0-9]+' "logs/$name" | head -1)" \
    "$(grep -oE 'broken after.*' "logs/$name" | cut -c1-200)"
}
while read -r line; do
  [ -z "$line" ] || [ "${line:0:1}" = "#" ] && continue
  while [ "$(jobs -rp | wc -l)" -ge "${JOBS:-4}" ]; do sleep 0.2; done
  one ${line/DERIVATIONS/$HERE/derivations} &
done <<'LIST'
# counterexamples in the unmodified collector
stale-negative-cache     RootedPathDeleted           model - sequential 0 3 1 query
stale-positive-cache     AddedPathIsNotValid         model - sequential 1 3 1 query new-process-collects
two-stores-one-process   RootedPathDeleted           model - sequential 2 3 2 shared
stale-link-race          RootedPathDeleted           model - concurrent 3 3 1 stages=2
reused-process-id-race   RootedPathDeleted           model - concurrent 4 2 3 stages=3 new-process-collects
internal-bug-message     CollectorReportedInternalBug model - concurrent 5 1 3 stages=5 bug-message
floating-keep-outputs    LivePathDeleted             policy-model - DERIVATIONS floating 0 1
# everything else holds
sequential-full          PASS model - sequential 2 4 2
sequential-leaf-first    PASS model - sequential 5 4 2
sequential-empty         PASS model - sequential 0 5 1
during-before-roots      PASS model - concurrent 5 2 3 stages=1
during-before-deletion   PASS model - concurrent 5 2 3 stages=4 in-process
during-first-deletion    PASS model - concurrent 5 2 3 stages=5
during-second-deletion   PASS model - concurrent 5 2 3 stages=6 in-process
interrupted-full         PASS model - interrupted 5 2 2
interrupted-leaf         PASS model - interrupted 1 3 1
keep-settings-0          PASS policy-model - DERIVATIONS build 0 4
keep-settings-1          PASS policy-model - DERIVATIONS build 1 4
keep-settings-2          PASS policy-model - DERIVATIONS build 2 4
keep-settings-3          PASS policy-model - DERIVATIONS build 3 4
specific-paths           PASS policy-model - DERIVATIONS specific 0 1
# negative controls
control-no-recheck       RootedPathInvalidated       model no-recheck concurrent 5 1 3 stages=5
control-no-wait          AcknowledgedDuringDeletion  model no-wait concurrent 5 1 3 stages=5
control-no-file          RootedPathDeleted           model no-temporary-roots sequential 2 2 2
control-delete-first     ValidPathMissingOnDisk      model delete-first interrupted 5 1 1
control-no-derivers      LivePathDeleted             policy-model no-derivers DERIVATIONS build 2 4
control-no-set-check     DeletedMoreThanAsked        policy-model no-specific-check DERIVATIONS specific 0 1
LIST
wait
