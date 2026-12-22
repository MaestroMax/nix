#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/derivations.hh"
#include "nix/store/derivation/aterm.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/experimental-features.hh"
#include "nix/util/logging.hh"
#include "nix/util/terminal.hh"
#include <csignal>
#include <cstdlib>
#include <fcntl.h>
#include <sys/wait.h>
#include <unistd.h>

using namespace nix;

static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;
static std::string last_source;

//VC: a C++ assert kills the process, so name the input that caused it
static void report_abort(int)
{
    (void) !write(2, "\nABORT while evaluating: ", 25);
    (void) !write(2, last_source.data(), last_source.size());
    (void) !write(2, "\n", 1);
    signal(SIGABRT, SIG_DFL);
    raise(SIGABRT);
}

//VC: a nix string can hold any bytes, a Rust string cannot
static rust::String lossy(std::string_view text)
{
    return rust::String::lossy(text.data(), text.size());
}

void nix_init(rust::Str scratch, rust::Str store)
{
    auto directory = std::string(scratch);
    setenv("HOME", directory.c_str(), 1);
    setenv("XDG_CACHE_HOME", directory.c_str(), 1);
    initLibStore(false);
    initGC();
    verbosity = lvlError;
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{settings.readOnlyMode};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>(std::make_shared<EvalState>(
        LookupPath{}, openStore(std::string(store)), *fetch_settings, *eval_settings, nullptr));
    signal(SIGABRT, report_abort);
}

static void select_features(uint8_t features)
{
    std::set<ExperimentalFeature> chosen;
    if (features & 1)
        chosen.insert(Xp::CaDerivations);
    if (features & 2)
        chosen.insert(Xp::ImpureDerivations);
    if (features & 4)
        chosen.insert(Xp::DynamicDerivations);
    if (features & 8)
        chosen.insert(Xp::GitHashing);
    experimentalFeatureSettings.experimentalFeatures = chosen;
}

static Value * evaluate(std::string_view source)
{
    auto & evaluator = **state;
    last_source = source;
    auto * expression = evaluator.parseExprFromString(std::string(source), evaluator.rootPath(CanonPath::root));
    auto * value = evaluator.allocValue();
    evaluator.eval(expression, *value);
    return value;
}

Instantiation instantiate(rust::Str source, uint8_t features, bool read_only)
{
    auto & evaluator = **state;
    auto & store = *evaluator.store;
    Instantiation result;
    result.reads_back = true;
    select_features(features);
    settings.readOnlyMode = read_only;
    try {
        auto * value = evaluate({source.data(), source.size()});
        evaluator.forceAttrs(*value, noPos, "");
        for (auto & attribute : value->attrs()->lexicographicOrder(evaluator.symbols)) {
            NixStringContext context;
            auto text = evaluator.forceString(*attribute->value, context, noPos, "");
            std::string rendered;
            for (auto & element : context)
                rendered += element.to_string() + ";";
            result.results.push_back({lossy(evaluator.symbols[attribute->name]), lossy(text), rendered});
            if (evaluator.symbols[attribute->name] == "drvPath")
                result.derivation_path = std::string(text);
        }
    } catch (BaseError & error) {
        //VC: only the message, without colours or traces, so results compare cleanly
        result.error = lossy(filterANSIEscapes(error.info().msg.str(), true));
    } catch (std::exception & error) {
        result.error = lossy(std::string("RAW EXCEPTION ") + error.what());
    }
    settings.readOnlyMode = false;
    if (!result.error.empty() || read_only)
        return result;

    auto path = store.parseStorePath(std::string(result.derivation_path));
    auto derivation = store.readDerivation(path);
    auto aterm = unparse(derivation, store);
    result.aterm = lossy(aterm);
    for (auto & input : derivation.inputs)
        result.inputs.push_back(lossy(input.to_string(store)));
    for (auto & [name, text] : derivation.env)
        result.environment.push_back({lossy(name), lossy(text), ""});
    result.is_structured = derivation.structuredAttrs.has_value();
    if (derivation.structuredAttrs)
        result.structured = lossy(derivation.structuredAttrs->unparse().second);
    //VC: a real store keeps only the ATerm, so the text must parse to the same derivation
    try {
        auto again = derivation::parse(
            store, std::move(aterm), derivation.name, derivation::defaultSupportWindowsStoreDir, experimentalFeatureSettings);
        result.reads_back = again == derivation;
        if (!result.reads_back)
            result.read_back_error = "parses to a different derivation";
    } catch (BaseError & error) {
        result.reads_back = false;
        result.read_back_error = filterANSIEscapes(error.info().msg.str(), true);
    }
    return result;
}

rust::String check_boolean(rust::Str source, uint8_t features)
{
    auto & evaluator = **state;
    select_features(features);
    try {
        auto * value = evaluate({source.data(), source.size()});
        return evaluator.forceBool(*value, noPos, "") ? "true" : "false";
    } catch (BaseError & error) {
        return "error: " + filterANSIEscapes(error.info().msg.str(), true);
    } catch (std::exception & error) {
        return std::string("RAW EXCEPTION ") + error.what();
    }
}

int32_t signal_in_child(rust::Str source, uint8_t features)
{
    auto child = fork();
    if (child == 0) {
        signal(SIGABRT, SIG_DFL);
        int null = open("/dev/null", O_WRONLY);
        dup2(null, 2);
        instantiate(source, features, false);
        _exit(0);
    }
    int status = 0;
    while (waitpid(child, &status, 0) < 0 && errno == EINTR)
        ;
    return WIFSIGNALED(status) ? WTERMSIG(status) : 0;
}
