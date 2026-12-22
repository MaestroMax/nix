#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/print.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/terminal.hh"
#include <sstream>
#include <sys/wait.h>
#include <unistd.h>

using namespace nix;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;
static size_t evaluations_since_reset = 0;

//VC: syntax trees are never freed inside one EvalState, so long searches replace it regularly
static void replace_state()
{
    state->reset();
    *state = std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr);
    //VC: fix the symbol numbering, because duplicate detection visits attributes in symbol order
    for (auto name : {"a", "b", "c", "n", "x", "s"})
        (*state)->symbols.create(name);
    evaluations_since_reset = 0;
}

void nix_init()
{
    initLibStore(false);
    initGC();
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>();
    replace_state();
}

//VC: like printValue, but every attribute is written as name@line, the line nix recorded for its definition
static void print_with_lines(EvalState & s, std::ostream & out, Value & v)
{
    if (v.type() != nAttrs) {
        printValue(s, out, v, PrintOptions{});
        return;
    }
    out << "{ ";
    for (auto & attribute : v.attrs()->lexicographicOrder(s.symbols)) {
        out << std::string_view(s.symbols[attribute->name]) << "@" << s.positions[attribute->pos].line << " = ";
        print_with_lines(s, out, *attribute->value);
        out << "; ";
    }
    out << "}";
}

rust::String evaluate(rust::Str source, bool with_lines)
{
    if (++evaluations_since_reset > 20000)
        replace_state();
    auto & s = **state;
    try {
        auto * e = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
        auto * v = s.allocValue();
        s.eval(e, *v);
        s.forceValueDeep(*v);
        std::ostringstream out;
        if (with_lines)
            print_with_lines(s, out, *v);
        else
            printValue(s, out, *v, PrintOptions{.force = true, .derivationPaths = false, .trackRepeated = false});
        return out.str();
    } catch (BaseError & error) {
        auto position = error.info().pos;
        throw std::runtime_error(
            std::to_string(position ? position->line : 0) + "|" + filterANSIEscapes(error.info().msg.str(), true));
    }
}

rust::String evaluate_isolated(rust::Str source, bool with_lines)
{
    int channel[2];
    if (pipe(channel) != 0)
        throw std::runtime_error("pipe failed");
    pid_t child = fork();
    if (child == 0) {
        std::string answer;
        try {
            answer = "+" + std::string(evaluate(source, with_lines));
        } catch (std::exception & error) {
            answer = std::string("-") + error.what();
        }
        (void) !write(channel[1], answer.data(), answer.size());
        _exit(0);
    }
    close(channel[1]);
    std::string answer;
    char buffer[4096];
    for (ssize_t count; (count = read(channel[0], buffer, sizeof buffer)) > 0;)
        answer.append(buffer, count);
    close(channel[0]);
    int status = 0;
    waitpid(child, &status, 0);
    if (WIFSIGNALED(status))
        throw std::runtime_error("signal " + std::to_string(WTERMSIG(status)));
    if (answer.starts_with("+"))
        return answer.substr(1);
    throw std::runtime_error(answer.empty() ? "no answer" : answer.substr(1));
}
