#include "nix/expr/primops.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-inline.hh"
#include <cstdlib>
#include <gc/gc.h>

using namespace nix;

//VC: register PRIMOP_COUNT trivial builtins, as an ordinary --plugin-files plugin would
static int register_many()
{
    auto count = std::atoi(std::getenv("PRIMOP_COUNT"));
    for (int i = 0; i < count; ++i)
        RegisterPrimOp({
            .name = "pluginFunction" + std::to_string(i),
            .args = {"argument"},
            .impl = [](EvalState & state, CallSite, Value * const * args, Value & v) { v.mkInt(1); },
        });
    //VC: compare what the garbage collector really allocated with what the builtins occupy
    RegisterPrimOp({
        .name = "builtinsStorage",
        .args = {"argument"},
        .impl = [](EvalState & state, CallSite, Value * const * args, Value & v) {
            auto * bindings = state.baseEnv.values[0]->attrs();
            auto used_slots = bindings->size();
            auto result = state.buildBindings(5);
            result.alloc("attrsAllocatedBytes").mkInt(GC_size(GC_base(const_cast<Bindings *>(bindings))));
            result.alloc("attrsUsedBytes").mkInt(sizeof(Bindings) + used_slots * sizeof(Attr));
            result.alloc("environmentAllocatedBytes").mkInt(GC_size(GC_base(&state.baseEnv)));
            result.alloc("environmentUsedBytes").mkInt(sizeof(Env) + used_slots * sizeof(Value *));
            result.alloc("names").mkInt(used_slots);
            v.mkAttrs(result);
        },
    });
    return count;
}

static int registered = register_many();
