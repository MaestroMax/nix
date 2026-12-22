//VC: does a set with one name inserted twice through the public C API survive a call to a set-pattern function?
#include <nix_api_util.h>
#include <nix_api_store.h>
#include <nix_api_expr.h>
#include <nix_api_value.h>
#include <stdio.h>
#include <string.h>

//VC: print the last error or OK
static void show(const char * step, nix_c_context * context)
{
    printf("%s: %s\n", step, nix_err_code(context) == NIX_OK ? "OK" : nix_err_msg(NULL, context, NULL));
    fflush(stdout);
}

//VC: primop that ignores its arguments and returns the identity function
static nix_value * identity;
static void return_identity(void * user_data, nix_c_context * context, EvalState * state, nix_value ** arguments, nix_value * result)
{
    nix_copy_value(context, result, identity);
}

int main(int count, char ** words)
{
    nix_c_context * context = nix_c_context_create();
    nix_libstore_init(context);
    nix_libexpr_init(context);
    Store * store = nix_store_open(context, "dummy://", NULL);
    EvalState * state = nix_state_create(context, NULL, store);
    show("state", context);
    nix_value * function = nix_alloc_value(context, state), * set = nix_alloc_value(context, state);
    nix_value * number = nix_alloc_value(context, state), * result = nix_alloc_value(context, state);
    nix_init_int(context, number, 1);
    identity = nix_alloc_value(context, state);
    nix_expr_eval_from_string(context, state, "x: x", ".", identity);

    if (count > 1 && !strcmp(words[1], "arity")) {
        for (int arity = 0; arity <= 9; arity += 1) {
            if (arity > 1 && arity < 8) continue;
            PrimOp * primop = nix_alloc_primop(context, return_identity, arity, "probe", NULL, "doc", NULL);
            nix_value * value = nix_alloc_value(context, state);
            nix_init_primop(context, value, primop);
            printf("arity %d ", arity);
            show("init", context);
            if (nix_err_code(context) != NIX_OK) continue;
            nix_value * arguments[9] = {number, number, number, number, number, number, number, number, number};
            nix_value_call_multi(context, state, value, 9, arguments, result);
            show("  nine arguments", context);
        }
        return 0;
    }

    nix_expr_eval_from_string(context, state, count > 1 ? words[1] : "{ a }: a", ".", function);
    show("function", context);
    BindingsBuilder * builder = nix_make_bindings_builder(context, state, 2);
    nix_bindings_builder_insert(context, builder, "a", number);
    show("first insert of a", context);
    nix_bindings_builder_insert(context, builder, "a", number);
    show("second insert of a", context);
    nix_make_attrs(context, set, builder);
    show("make_attrs", context);
    printf("size %u\n", nix_get_attrs_size(context, set));
    nix_value_call(context, state, function, set, result);
    show("call", context);
    return 0;
}
