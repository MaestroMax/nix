#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/print.hh"
#include "nix/expr/repl-exit-status.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/terminal.hh"
#include "nix/util/strings.hh"
#include <fcntl.h>
#include <signal.h>
#include <sstream>
#include <sys/wait.h>
#include <unistd.h>

using namespace nix;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;
static std::shared_ptr<Store> * dummy_store;
static size_t evaluations_on_this_state = 0;
constexpr size_t evaluations_before_reset = 20000;

//VC: a new evaluator, so that parsed expressions and position tables do not pile up over a million programs
static void reset_state()
{
    state->reset();
    *state = std::allocate_shared<EvalState>(traceable_allocator<EvalState>(),
        LookupPath{}, ref<Store>(*dummy_store), *fetch_settings, *eval_settings, nullptr);
    //VC: fixes the symbol order of the two names, whatever program comes first; the event alphabet is symmetric in them
    (*state)->symbols.create("a");
    (*state)->symbols.create("b");
    evaluations_on_this_state = 0;
}

void nix_init()
{
    initLibStore(false);
    initGC();
    verbosity = lvlError;
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    dummy_store = new std::shared_ptr<Store>(openStore("dummy://").get_ptr());
    state = new std::shared_ptr<EvalState>();
    reset_state();
}

//VC: print one value the way both the evaluator probe and the debugger probe compare it
static std::string print_deep(EvalState & evaluator, Value & value)
{
    evaluator.forceValueDeep(value);
    std::ostringstream out;
    printValue(evaluator, out, value, PrintOptions{.force = true, .derivationPaths = false});
    return out.str();
}

rust::String evaluate(rust::Str source)
{
    if (++evaluations_on_this_state > evaluations_before_reset)
        reset_state();
    auto & evaluator = **state;
    try {
        auto * expression = evaluator.parseExprFromString(std::string(source), evaluator.rootPath(CanonPath::root));
        auto * value = evaluator.allocValue();
        evaluator.eval(expression, *value);
        return print_deep(evaluator, *value);
    } catch (BaseError & error) {
        throw std::runtime_error(filterANSIEscapes(error.info().msg.str(), true));
    }
}

static int answer_pipe = -1;
static std::vector<std::string> * names_to_show;

//VC: stands in for the interactive repl; reports what the user would see for each name, then ends the child
static ReplExitStatus report_scope(ref<EvalState> evaluator, const ValMap & shown)
{
    std::string answer;
    for (auto & name : *names_to_show) {
        auto found = shown.find(name);
        if (found == shown.end())
            continue;
        std::string text;
        try {
            text = print_deep(*evaluator, *found->second);
        } catch (BaseError & error) {
            text = "error " + filterANSIEscapes(error.info().msg.str(), true);
        }
        answer += name + "=" + text + ";";
    }
    answer = "stop:" + answer;
    (void) !write(answer_pipe, answer.data(), answer.size());
    _exit(0);
}

rust::String debugger_view(rust::Str source, rust::Str names)
{
    int ends[2];
    if (pipe(ends) != 0)
        throw std::runtime_error("pipe");
    auto child = fork();
    if (child == 0) {
        close(ends[0]);
        answer_pipe = ends[1];
        GC_disable();
        //VC: the child must not write the error report of every probe to the terminal
        auto quiet = open("/dev/null", O_WRONLY);
        dup2(quiet, 1);
        dup2(quiet, 2);
        for (auto signal_number : {SIGSEGV, SIGABRT, SIGBUS})
            signal(signal_number, SIG_DFL);
        names_to_show = new std::vector<std::string>(tokenizeString<std::vector<std::string>>(std::string(names), ","));
        auto & evaluator = **state;
        evaluator.debugRepl = &report_scope;
        std::string answer = "no stop";
        try {
            auto * expression = evaluator.parseExprFromString(std::string(source), evaluator.rootPath(CanonPath::root));
            auto * value = evaluator.allocValue();
            evaluator.eval(expression, *value);
            print_deep(evaluator, *value);
        } catch (BaseError & error) {
            answer = "no stop: " + filterANSIEscapes(error.info().msg.str(), true);
        }
        (void) !write(ends[1], answer.data(), answer.size());
        _exit(0);
    }
    close(ends[1]);
    std::string answer;
    char buffer[4096];
    for (ssize_t count; (count = read(ends[0], buffer, sizeof buffer)) > 0;)
        answer.append(buffer, count);
    close(ends[0]);
    int status = 0;
    waitpid(child, &status, 0);
    if (WIFSIGNALED(status))
        return "crash " + std::to_string(WTERMSIG(status));
    return answer;
}
