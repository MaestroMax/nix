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
#include "nix/expr/value-to-json.hh"
#include "nix/store/parsed-derivations.hh"
#include <nlohmann/json.hpp>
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

//VC: the tree, for both the original layout (a member) and the shared layout (an accessor)
static const nlohmann::json::object_t & tree_of(const auto & attributes)
{
    if constexpr (requires { attributes.tree(); })
        return attributes.tree();
    else
        return attributes.structuredAttrs;
}

//VC: run an encoder; an exception becomes text, so that error behaviour is compared too
static rust::Vec<uint8_t> capture(auto && encoder)
{
    std::string text;
    try {
        text = encoder();
    } catch (std::exception & error) {
        text = std::string("error: ") + error.what();
    }
    rust::Vec<uint8_t> bytes;
    for (auto byte : text)
        bytes.push_back(static_cast<uint8_t>(byte));
    return bytes;
}

Encodings encode(rust::Slice<const uint8_t> source)
{
    auto & evaluator = **state;
    std::string text(reinterpret_cast<const char *>(source.data()), source.size());
    auto * expression = evaluator.parseExprFromString(text, evaluator.rootPath(CanonPath::root));
    auto * value = evaluator.allocValue();
    evaluator.eval(expression, *value);
    nlohmann::json::object_t tree;
    NixStringContext context;
    for (auto & attribute : value->attrs()->lexicographicOrder(evaluator.symbols))
        tree.emplace(
            evaluator.symbols[attribute->name],
            printValueAsJSON(evaluator, true, *attribute->value, noPos, context));
    const auto original = tree;

    Encodings result;
    result.reference = capture([&] { return static_cast<nlohmann::json>(original).dump(); });
    StructuredAttrs structured{std::move(tree)};
    const auto copy = structured;
    result.first = capture([&] { return structured.unparse().second; });
    result.second = capture([&] { return structured.unparse().second; });
    result.copied = capture([&] { return copy.unparse().second; });
    result.reparsed = capture([&] { return StructuredAttrs::parse(static_cast<nlohmann::json>(original).dump()).unparse().second; });
    result.primop = capture([&] {
        std::ostringstream out;
        try {
            printValueAsJSON(evaluator, true, *value, noPos, out, context);
        } catch (JSONSerializationError & error) {
            //VC: the primop wraps the library's message in a nix error; compare the message itself
            auto message = filterANSIEscapes(error.info().msg.str(), true);
            throw std::runtime_error(message.substr(std::string_view("JSON serialization error: ").size()));
        }
        return out.str();
    });
    result.tree_kept = tree_of(structured) == original;
    return result;
}
