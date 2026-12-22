#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-error.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/primops.hh"
#include "nix/expr/print.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/configuration.hh"
#include "nix/util/logging.hh"
#include "nix/util/signals.hh"
#include "nix/util/terminal.hh"
#include <sstream>

using namespace nix;

constexpr unsigned int call_depth_limit = 40;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * evaluator;
static std::vector<int64_t> events;
static uint8_t flaky_outcome = 0;
static Expr * graph = nullptr;

enum FlakyOutcome : uint8_t { Succeeds, Throws, IsInterrupted, IsRecoverable, ExceedsDepth };

//VC: __event n e: note that n happened, then return e
static void prim_event(EvalState & state, CallSite, Value * const * args, Value & v)
{
    events.push_back(state.forceInt(*args[0], noPos, "event label").value);
    state.forceValue(*args[1], noPos);
    v = *args[1];
}

//VC: __flaky n: an operation whose outcome is chosen by the model, like an interruptible fetch
static void prim_flaky(EvalState & state, CallSite, Value * const * args, Value & v)
{
    events.push_back(state.forceInt(*args[0], noPos, "flaky label").value);
    switch (FlakyOutcome(flaky_outcome)) {
    case Succeeds: v.mkInt(10); return;
    case Throws: state.error<ThrownError>("flaky").debugThrow();
    case IsInterrupted: throw Interrupted("interrupted by the user");
    case IsRecoverable: state.error<RecoverableEvalError>("retry me").debugThrow();
    case ExceedsDepth: state.error<StackOverflowError>().debugThrow();
    }
}

static RegisterPrimOp register_event({.name = "__event", .args = {"label", "value"}, .impl = prim_event});
static RegisterPrimOp register_flaky({.name = "__flaky", .args = {"label"}, .impl = prim_flaky});

//VC: warnings are not part of any rule here
struct SilentLogger : Logger
{
    void log(Verbosity, std::string_view) noexcept override {}
    void logEI(const ErrorInfo &) noexcept override {}
    void warn(const std::string &) noexcept override {}
};

void reset_evaluator()
{
    delete evaluator;
    evaluator = nullptr;
    graph = nullptr;
    static auto * store = new ref<Store>(openStore("dummy://"));
    evaluator = new std::shared_ptr<EvalState>(
        std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, *store, *fetch_settings, *eval_settings, nullptr));
}

void nix_init()
{
    initLibStore(false);
    initGC();
    logger = new SilentLogger;
    experimentalFeatureSettings.experimentalFeatures.get();
    experimentalFeatureSettings.set("experimental-features", "pipe-operators");
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    eval_settings->maxCallDepth = call_depth_limit;
    reset_evaluator();
}

//VC: run an action and describe what it threw by kind, because wording is not part of the rules
template<typename Action>
static std::string describe(Action && action)
{
    try {
        return action();
    } catch (ThrownError & error) {
        return "throw " + filterANSIEscapes(error.info().msg.str(), true);
    } catch (InfiniteRecursionError &) {
        return "cycle";
    } catch (StackOverflowError &) {
        return "overflow";
    } catch (RecoverableEvalError &) {
        return "recoverable";
    } catch (Interrupted &) {
        return "interrupted";
    } catch (TypeError &) {
        return "mismatch";
    } catch (UndefinedVarError & error) {
        return "undefined " + filterANSIEscapes(error.info().msg.str(), true);
    } catch (EvalError &) {
        return "mismatch";
    } catch (BaseError & error) {
        return "other " + filterANSIEscapes(error.info().msg.str(), true);
    }
}

//VC: weak head normal form as text
static std::string show_head(Value & value)
{
    if (value.type() == nInt)
        return "int " + std::to_string(value.integer().value);
    if (value.type() == nFunction)
        return "function";
    return "unexpected type " + std::string(showType(value));
}

//VC: take the events noted since the last call
static std::string take_events()
{
    std::string text;
    for (auto label : events)
        text += (text.empty() ? "" : " ") + std::to_string(label);
    events.clear();
    return text;
}

rust::String force_twice(rust::Str source)
{
    auto & state = **evaluator;
    events.clear();
    std::string report;
    auto * value = state.allocValue();
    auto parsed = describe([&]() {
        value->mkThunk(&state.baseEnv, state.parseExprFromString(std::string(source), state.rootPath(CanonPath::root)));
        return std::string();
    });
    if (!parsed.empty())
        return "unparsable " + parsed;
    for (int round = 0; round < 2; round++) {
        report += (round ? ";" : "") + describe([&]() {
            state.forceValue(*value, noPos);
            return show_head(*value);
        });
        report += ";" + take_events();
    }
    return report;
}

rust::String force_deeply(rust::Str source)
{
    auto & state = **evaluator;
    events.clear();
    auto report = describe([&]() {
        auto * value = state.allocValue();
        state.eval(state.parseExprFromString(std::string(source), state.rootPath(CanonPath::root)), *value);
        state.forceValueDeep(*value);
        std::ostringstream out;
        printValue(state, out, *value, PrintOptions{.force = true, .derivationPaths = false, .trackRepeated = false});
        return out.str();
    });
    return report + ";" + take_events();
}

rust::String force_graph(rust::Slice<const uint8_t> steps)
{
    auto & state = **evaluator;
    if (!graph)
        graph = state.parseExprFromString(
            "let origin = __flaky 0; in [ origin (origin + 1) (map (i: origin + i) [ 2 ]) (map __flaky [ 1 ]) ]",
            state.rootPath(CanonPath::root));
    auto * list = state.allocValue();
    state.eval(graph, *list);
    Value * nodes[4];
    for (size_t index = 0; index < 4; index++)
        nodes[index] = list->listView()[index];
    //VC: the last two are forced to lists so that their single element is a delayed application (tApp)
    for (size_t index = 2; index < 4; index++) {
        state.forceValue(*nodes[index], noPos);
        nodes[index] = nodes[index]->listView()[0];
    }
    events.clear();
    std::string report;
    for (size_t position = 0; position + 1 < steps.size(); position += 2) {
        flaky_outcome = steps[position + 1];
        auto & node = *nodes[steps[position]];
        report += describe([&]() {
            state.forceValue(node, noPos);
            return show_head(node);
        });
        report += ":" + take_events() + ";";
    }
    return report;
}
