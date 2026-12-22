#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/primops.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/terminal.hh"
#include <map>

using namespace nix;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;

//VC: __gatherN returns its N arguments unforced and in order; __lastN returns its last argument, so it can be over-applied
static void register_probe_primops()
{
    for (size_t arity = 1; arity <= maxPrimOpArity; ++arity) {
        new RegisterPrimOp(PrimOp{
            .name = "__gather" + std::to_string(arity),
            .arity = arity,
            .impl = [arity](EvalState & s, CallSite, Value * const * args, Value & v) {
                auto list = s.buildList(arity);
                for (size_t index = 0; index < arity; ++index)
                    list[index] = args[index];
                v.mkList(list);
            }});
        new RegisterPrimOp(PrimOp{
            .name = "__last" + std::to_string(arity),
            .arity = arity,
            .impl = [arity](EvalState & s, CallSite, Value * const * args, Value & v) {
                s.forceValue(*args[arity - 1], noPos);
                v = *args[arity - 1];
            }});
    }
}

void nix_init(rust::Slice<const rust::Str> names_to_intern)
{
    initLibStore(false);
    initGC();
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    //VC: far above any finite call in the models, low enough that endless functors fail quickly
    eval_settings->maxCallDepth = 300;
    register_probe_primops();
    state = new std::shared_ptr<EvalState>(
        std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr));
    for (auto name : names_to_intern)
        (*state)->symbols.create(std::string_view(name.data(), name.size()));
}

//VC: parsed code is immutable, so it is cached; every Value is made afresh for each call
static Expr * expression(rust::Str source)
{
    static std::map<std::string, Expr *, std::less<>> cache;
    std::string_view view(source.data(), source.size());
    auto found = cache.find(view);
    if (found != cache.end())
        return found->second;
    auto & s = **state;
    auto * parsed = s.parseExprFromString(std::string(view), s.rootPath(CanonPath::root));
    cache.emplace(std::string(view), parsed);
    return parsed;
}

static std::string describe(const BaseError & error)
{
    return "error: " + filterANSIEscapes(error.info().msg.str(), true);
}

//VC: print a value, turning a failure inside a list or set into text at that place, so laziness stays visible
static std::string render(Value & value)
{
    auto & s = **state;
    try {
        s.forceValue(value, noPos);
    } catch (BaseError & error) {
        return "<" + describe(error) + ">";
    }
    switch (value.type()) {
    case nInt: return std::to_string(value.integer().value);
    case nString: return std::string(value.string_view());
    case nFunction: return "<function>";
    case nList: {
        std::string text = "[";
        for (auto * element : value.listView())
            text += " " + render(*element);
        return text + " ]";
    }
    case nAttrs: {
        std::string text = "{";
        for (auto * attribute : value.attrs()->lexicographicOrder(s.symbols))
            text += " " + std::string(s.symbols[attribute->name]) + "=" + render(*attribute->value);
        return text + " }";
    }
    default: return "<unexpected type>";
    }
}

static std::vector<Value *> delayed_values(rust::Slice<const rust::Str> sources)
{
    auto & s = **state;
    std::vector<Value *> values;
    for (auto source : sources) {
        values.push_back(s.allocValue());
        values.back()->mkThunk(&s.baseEnv, expression(source));
    }
    return values;
}

//VC: std::vector memory is not scanned by the collector, so argument arrays live in collected memory
static std::span<Value * const> collected(const std::vector<Value *> & values)
{
    auto ** copy = (Value **) (**state).mem.allocBytes(sizeof(Value *) * (values.size() + 1));
    std::ranges::copy(values, copy);
    return {copy, values.size()};
}

static std::string finished(Value & value)
{
    if (value.isThunk() || value.isApp())
        return "result is not in weak head normal form";
    return render(value);
}

rust::String call_in_groups(rust::Str callee, rust::Slice<const rust::Str> arguments, rust::Slice<const size_t> group_sizes)
{
    auto & s = **state;
    GC_disable();
    auto values = delayed_values(arguments);
    std::span<Value * const> remaining = collected(values);
    GC_enable();
    try {
        //VC: the function lives on the stack and is overwritten after each call, as in ExprCall::eval, so a kept pointer to it shows up
        Value current;
        s.eval(expression(callee), current);
        for (auto size : group_sizes) {
            Value next;
            s.callFunction(current, remaining.first(size), next, noPos);
            if (next.isThunk() || next.isApp())
                return "result is not in weak head normal form";
            remaining = remaining.subspan(size);
            current.mkInt(666);
            current = next;
        }
        return finished(current);
    } catch (BaseError & error) {
        return describe(error);
    }
}

rust::String call_delayed(rust::Str callee, rust::Slice<const rust::Str> arguments)
{
    auto & s = **state;
    GC_disable();
    auto values = delayed_values(arguments);
    std::span<Value * const> remaining = collected(values);
    GC_enable();
    try {
        Value * current = s.allocValue();
        current->mkThunk(&s.baseEnv, expression(callee));
        for (auto * argument : remaining) {
            Value * next = s.allocValue();
            next->mkApp(current, argument);
            current = next;
        }
        s.forceValue(*current, noPos);
        return finished(*current);
    } catch (BaseError & error) {
        return describe(error);
    }
}

rust::Vec<rust::String> call_shared_prefix(rust::Str callee, rust::Slice<const rust::Str> prefix, rust::Slice<const rust::Str> first, rust::Slice<const rust::Str> second)
{
    auto & s = **state;
    GC_disable();
    std::span<Value * const> groups[4] = {
        collected(delayed_values(prefix)), collected(delayed_values(first)), collected(delayed_values(second)), collected(delayed_values(first))};
    GC_enable();
    rust::Vec<rust::String> results;
    try {
        Value * function = s.allocValue();
        s.eval(expression(callee), *function);
        Value * partial = s.allocValue();
        s.callFunction(*function, groups[0], *partial, noPos);
        Value * outcomes[3] = {};
        std::string failures[3];
        //VC: all three calls finish before any result is looked at, so a call that disturbs an earlier result shows up
        for (size_t index = 0; index < 3; ++index) {
            outcomes[index] = s.allocValue();
            try {
                s.callFunction(*partial, groups[index + 1], *outcomes[index], noPos);
            } catch (BaseError & error) {
                failures[index] = describe(error);
            }
        }
        for (size_t index = 0; index < 3; ++index)
            results.push_back(failures[index].empty() ? finished(*outcomes[index]) : failures[index]);
    } catch (BaseError & error) {
        for (size_t index = 0; index < 3; ++index)
            results.push_back(describe(error));
    }
    return results;
}

bool call_depth_is_balanced()
{
    auto & s = **state;
    auto before = eval_settings->maxCallDepth.get();
    Value function, argument, result;
    s.eval(expression("x: 1"), function);
    argument.mkInt(1);
    eval_settings->maxCallDepth = 0;
    bool balanced = true;
    try {
        s.callFunction(function, argument, result, noPos);
    } catch (BaseError &) {
        balanced = false;
    }
    eval_settings->maxCallDepth = before;
    return balanced;
}
