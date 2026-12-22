#!/usr/bin/env bash
#VC: usage: KLAW_WORK=<candidate build> negative-controls.sh CANDIDATE_CHECKOUT
#VC: breaks the free lists in four ways and expects the named failure each time; one control must pass
set -uo pipefail
D=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CHECKOUT=$(realpath "$1")
HEADER=src/libexpr/include/nix/expr/eval-inline.hh
SCRATCH=$(mktemp -d)
export CARGO_TARGET_DIR=$KLAW_WORK/model-target
failures=0

#VC: arguments: name, expected rule, text of the model's output
report() {
  if grep -q "$2" <<< "$3"; then echo "ok    $1: $(grep -m1 -o "$2" <<< "$3")"; else echo "WRONG $1: $(tail -n 3 <<< "$3" | cut -c1-300)"; failures=1; fi
}

#VC: arguments: name, expected rule, old text, new text; the old text must occur exactly once
header_control() {
  mkdir -p "$SCRATCH/$1/nix/expr"
  python3 - "$CHECKOUT/$HEADER" "$SCRATCH/$1/nix/expr/eval-inline.hh" "$3" "$4" <<'P' || exit 1
import pathlib, sys
source, target, old, new = sys.argv[1:]
text = pathlib.Path(source).read_text()
assert text.count(old) == 1, f"{old!r} occurs {text.count(old)} times"
pathlib.Path(target).write_text(text.replace(old, new))
P
  (cd "$D/model" && NIX_MUTANT_INCLUDE=$SCRATCH/$1 ../../kx cargo build -q 2>&1 | tail -n 5)
  report "$1" "$2" "$(timeout 60 "$D/../kx" "$CARGO_TARGET_DIR/debug/nixklaw" 4 2>&1)"
}

header_control link-word-not-cleared NewMemoryIsZeroed 'GC_NEXT(p) = nullptr;' ''
#VC: the shortest failure is one block that contains the link word of its neighbour
header_control size-rounded-down NewMemoryIsZeroed '(n + GC_GRANULE_BYTES - 1) / GC_GRANULE_BYTES' '(n + 7) / GC_GRANULE_BYTES'
header_control list-not-advanced LiveBlocksDoNotOverlap 'head = GC_NEXT(p);' ';'

(cd "$D/model" && ../../kx cargo build -q 2>&1 | tail -n 5)
#VC: arguments: eval.cc to preload, name of the shared object; prints the model's output and exit status
preloaded() {
  "$CHECKOUT/klaw-harness/mutant.sh" src/libexpr/eval.cc "$1" "$SCRATCH/$2.so" 2>&1 | tail -n 5
  timeout 60 "$D/../kx" env LD_PRELOAD="$SCRATCH/$2.so" "$CARGO_TARGET_DIR/debug/nixklaw" 4 2>&1
  echo "status $?"
}

#VC: the same file without a mutation must pass, so a failure below comes from the mutation and not from preloading
report unchanged-file-preloaded PASS "$(preloaded "$CHECKOUT/src/libexpr/eval.cc" unchanged)"

#VC: the lists live in ordinary memory, so a collection frees blocks that are still on a list.
#VC: their link words are then overwritten, and the allocator follows one: status 139 is a segmentation fault
sed 's/GC_MALLOC_UNCOLLECTABLE(sizeof(emptyFreeLists))/calloc(1, sizeof(emptyFreeLists))/' "$CHECKOUT/src/libexpr/eval.cc" > "$SCRATCH/not-a-root.cc"
cmp -s "$CHECKOUT/src/libexpr/eval.cc" "$SCRATCH/not-a-root.cc" && { echo "WRONG lists-not-a-root: nothing was changed"; exit 1; }
report lists-not-a-root 'NewMemoryIsZeroed\|LiveBlocks\|status 139' "$(preloaded "$SCRATCH/not-a-root.cc" not-a-root)"
exit $failures
