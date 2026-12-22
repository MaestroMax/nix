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

using namespace nix;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;

void nix_init()
{
    initLibStore(false);
    initGC();
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>(
        std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr));
}

rust::String evaluate(rust::Str source)
{
    auto & s = **state;
    try {
    auto * e = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
    auto * v = s.allocValue();
    s.eval(e, *v);
    s.forceValueDeep(*v);
    std::ostringstream out;
    printValue(s, out, *v, PrintOptions{.force = true, .derivationPaths = false});
    return out.str();
    } catch (BaseError & error) {
        //VC: only the message, without colours or traces, so results compare cleanly
        throw std::runtime_error(filterANSIEscapes(error.info().msg.str(), true));
    }
}
