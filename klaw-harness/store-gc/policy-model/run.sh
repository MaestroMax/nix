#!/usr/bin/env bash
#VC: run one model configuration in its own process id namespace, so that the scan of /proc is short and repeatable
#VC: MUTANT=file.so preloads a mutated copy of gc.cc (negative control); LIMIT is the time limit in seconds
cd "$(dirname "${BASH_SOURCE[0]}")"
exec unshare --pid --fork --mount-proc env -i PATH="$PATH" HOME=/root ${REPORT_ALL:+REPORT_ALL=1} ${SHOW:+SHOW=1} \
  timeout "${LIMIT:-60}" env ${MUTANT:+LD_PRELOAD=$MUTANT} ./target/debug/nixklaw "$@"
