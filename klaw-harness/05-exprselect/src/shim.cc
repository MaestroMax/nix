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

using namespace nix;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;
static std::array<uint32_t, 8> probe_counts;

//VC: `__probe index value` returns value and counts how often it was evaluated
static RegisterPrimOp register_probe({
    .name = "__probe",
    .args = {"index", "value"},
    .impl =
        [](EvalState & s, CallSite, Value * const * args, Value & v) {
            probe_counts.at(s.forceInt(*args[0], noPos, "").value)++;
            s.forceValue(*args[1], noPos);
            v = *args[1];
        },
});

void nix_init()
{
    initLibStore(false);
    initGC();
    settings.readOnlyMode = true;
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>(
        std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr));
}

//VC: error text without colours or traces
static std::string message_of(const BaseError & error)
{
    return "!" + filterANSIEscapes(error.info().msg.str(), true);
}

//VC: canonical text of a value; an attribute that throws is shown in place instead of failing the whole value
static std::string describe(EvalState & s, Value & v)
{
    try {
        s.forceValue(v, noPos);
    } catch (BaseError & error) {
        return message_of(error);
    }
    switch (v.type()) {
    case nInt:
        return std::to_string(v.integer().value);
    case nBool:
        return v.boolean() ? "true" : "false";
    case nFunction:
        return "<function>";
    case nAttrs: {
        std::string text = "{";
        for (auto & attr : v.attrs()->lexicographicOrder(s.symbols))
            text += std::string(s.symbols[attr->name]) + "=" + describe(s, *attr->value) + ";";
        return text + "}";
    }
    default:
        return "<" + std::string(showType(v)) + ">";
    }
}

rust::Vec<Observation> evaluate_forms(rust::Str source, uint32_t probe_count)
{
    auto & s = **state;
    auto * expression = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
    auto * function = s.allocValue();
    s.eval(expression, *function);

    //VC: a new call gives every form unevaluated thunks
    auto call = [&]() {
        auto * forms = s.allocValue();
        s.callFunction(*function, Value::vNull, *forms, noPos);
        s.forceList(*forms, noPos, "");
        return forms;
    };

    rust::Vec<Observation> observations;
    auto form_count = call()->listSize();
    for (size_t index = 0; index < form_count; index++) {
        auto * forms = call();
        probe_counts.fill(0);
        Observation observation;
        observation.fresh = describe(s, *forms->listView()[index]);
        for (uint32_t probe = 0; probe < probe_count; probe++)
            observation.name_evaluations.push_back(probe_counts[probe]);
        observations.push_back(std::move(observation));
    }
    auto * shared = call();
    for (size_t index = 0; index < form_count; index++)
        observations[index].shared = describe(s, *shared->listView()[index]);
    return observations;
}

FinalSelect final_select(rust::Str source)
{
    auto & s = **state;
    auto * expression = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
    auto * select = dynamic_cast<ExprSelect *>(expression);
    if (!select)
        throw std::runtime_error("not a select expression");
    FinalSelect result{};
    auto * attrs = s.allocValue();
    try {
        auto name = select->evalExceptFinalSelect(s, s.baseEnv, *attrs);
        result.name = std::string(s.symbols[name]);
        result.is_attrs = attrs->type() == nAttrs;
        result.has_name = result.is_attrs && attrs->attrs()->get(name);
        result.attrs = describe(s, *attrs);
    } catch (BaseError & error) {
        result.attrs = message_of(error);
    }
    auto * whole = s.allocValue();
    try {
        s.eval(expression, *whole);
        result.whole = describe(s, *whole);
    } catch (BaseError & error) {
        result.whole = message_of(error);
    }
    return result;
}
