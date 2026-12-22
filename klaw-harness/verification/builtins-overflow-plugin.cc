#include "nix/expr/primops.hh"
#include "nix/expr/eval-inline.hh"
#include <cstdlib>
using namespace nix;

//VC: registers EXTRA_BUILTINS trivial builtins, through the documented plugin interface
static struct Register
{
    Register()
    {
        int count = atoi(getenv("EXTRA_BUILTINS"));
        for (int i = 0; i < count; ++i)
            RegisterPrimOp{PrimOp{
                .name = "extraBuiltin" + std::to_string(i),
                .arity = 1,
                .impl = [](EvalState &, CallSite, Value * const *, Value & v) { v.mkInt(1); },
            }};
    }
} registration;
