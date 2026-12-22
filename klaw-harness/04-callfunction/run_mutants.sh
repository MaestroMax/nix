#VC: negative controls: every mutated callFunction must break a named rule
cd "$(dirname "$0")"
for mutant in ${MUTANTS:-swap-buffer chain-in-place functor-shares-self ignore-ellipsis accept-extra default-in-outer-order overwrite-function keep-stack-function}; do
    for model in ${MODELS:-formals grouping long}; do
        echo "### $mutant / $model"
        ../kx timeout 90 env ONLY=$model LD_PRELOAD=$PWD/mutants/$mutant.so ./target/debug/nixklaw 2>&1 | grep -v "^symbol\|cover\|^==" | cut -c1-220 | head -${LINES_SHOWN:-6}
    done
done
