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
static size_t evaluations_on_this_state = 0;

//VC: a fresh evaluator now and then, so that parsed sources do not pile up
static void renew_state()
{
    *state = std::allocate_shared<EvalState>(traceable_allocator<EvalState>(),
        LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr);
    evaluations_on_this_state = 0;
}

void nix_init()
{
    initLibStore(false);
    initGC();
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>();
    renew_state();
}

//VC: message only, one line, no colours
static std::string plain_message(const BaseError & error)
{
    return filterANSIEscapes(error.info().msg.str(), true);
}

//VC: source line of a position, 0 when unknown
static uint32_t line_of(EvalState & s, PosIdx position)
{
    return position ? s.positions[position].line : 0;
}

//VC: force one value and describe it, turning an evaluation error into text so other attributes still get checked
static std::string describe_value(EvalState & s, Value & value, bool reversed)
{
    try {
        s.forceValue(value, noPos);
    } catch (BaseError & error) {
        return "!" + plain_message(error);
    }
    if (value.type() == nInt)
        return std::to_string(value.integer().value);
    if (value.type() == nString)
        return "\"" + std::string(value.string_view()) + "\"";
    if (value.type() == nNull)
        return "null";
    if (value.type() != nAttrs)
        return "unexpected type";
    std::vector<std::string> parts;
    auto ordered = value.attrs()->lexicographicOrder(s.symbols);
    if (reversed)
        std::ranges::reverse(ordered);
    for (auto * attribute : ordered)
        parts.push_back(std::string(s.symbols[attribute->name]) + "=" + describe_value(s, *attribute->value, reversed) + ";");
    if (reversed)
        std::ranges::reverse(parts);
    std::string out = "{";
    for (auto & part : parts)
        out += part;
    return out + "}";
}

//VC: the Bindings contract: strictly ascending by symbol, size() equals what iteration yields, get() finds each
static void check_structure(const Bindings & bindings)
{
    size_t count = 0;
    const Attr * previous = nullptr;
    for (auto & attribute : bindings) {
        if (previous && !(previous->name < attribute.name))
            throw std::logic_error("STRUCTURE not strictly sorted");
        if (bindings.get(attribute.name) != &attribute)
            throw std::logic_error("STRUCTURE get() does not find an iterated attribute");
        if (!attribute.value)
            throw std::logic_error("STRUCTURE null value");
        previous = &attribute;
        ++count;
    }
    if (count != bindings.size())
        throw std::logic_error("STRUCTURE size mismatch");
}

static std::string describe_once(EvalState & s, Expr * expression, bool reversed)
{
    Value & value = *s.allocValue();
    s.eval(expression, value);
    s.forceAttrs(value, noPos, "");
    check_structure(*value.attrs());
    std::vector<std::string> parts;
    auto ordered = value.attrs()->lexicographicOrder(s.symbols);
    if (reversed)
        std::ranges::reverse(ordered);
    for (auto * attribute : ordered)
        parts.push_back(
            std::string(s.symbols[attribute->name]) + "=" + describe_value(s, *attribute->value, reversed) + "@"
            + std::to_string(line_of(s, attribute->pos)) + ";");
    if (reversed)
        std::ranges::reverse(parts);
    std::string out = std::to_string(line_of(s, value.attrs()->pos)) + ";";
    for (auto & part : parts)
        out += part;
    if (Bindings::emptyBindings.size() != 0 || Bindings::emptyBindings.pos)
        throw std::logic_error("STRUCTURE the shared empty Bindings was modified");
    return out;
}

rust::String describe_attribute_set(rust::Str source)
{
    if (++evaluations_on_this_state > 20000)
        renew_state();
    auto & s = **state;
    try {
        auto * expression = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
        std::string first;
        std::string second;
        std::exception_ptr first_error;
        std::string first_message;
        try {
            first = describe_once(s, expression, false);
        } catch (BaseError & error) {
            first_error = std::current_exception();
            first_message = plain_message(error);
        }
        try {
            second = describe_once(s, expression, true);
        } catch (BaseError & error) {
            if (!first_error || first_message != plain_message(error))
                throw std::logic_error("SECOND evaluation of the same AST failed: " + plain_message(error));
            throw;
        }
        if (first_error || first != second)
            throw std::logic_error("SECOND evaluation of the same AST gave " + second + " after " + first + first_message);
        return first;
    } catch (BaseError & error) {
        throw std::runtime_error(plain_message(error));
    }
}
