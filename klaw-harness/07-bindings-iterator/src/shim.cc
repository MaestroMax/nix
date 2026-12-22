#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/attr-set.hh"
#include "nix/expr/print.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/terminal.hh"
#include <sstream>

using namespace nix;

//VC: explicit instantiation may name private members, so this reads the layer count without editing nix
template<auto Member>
struct RevealLayerCount
{
    friend uint32_t reveal_layer_count(const Bindings & bindings)
    {
        return bindings.*Member;
    }
};
uint32_t reveal_layer_count(const Bindings & bindings);
template struct RevealLayerCount<&Bindings::numLayers>;

static EvalMemory * memory;
static SymbolTable * symbols;
static std::vector<Symbol> names;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;
static int evaluations_since_reset = 0;
static constexpr int evaluations_per_state = 5000;

constexpr uint32_t end_marker = 99;
constexpr uint32_t flag_marker = 98;

void nix_init()
{
    initLibStore(false);
    initGC();
    memory = new EvalMemory();
    symbols = new SymbolTable(StaticEvalSymbols::staticSymbolTable());
    //VC: symbol ids grow in creation order, so names[i] < names[j] iff i < j
    for (int i = 0; i < 8; ++i)
        names.push_back(symbols->create("n" + std::to_string(i)));
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>();
}

//VC: Value* carries the plain value id; it is never dereferenced
static const Bindings * build(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths)
{
    const Bindings * top = nullptr;
    size_t offset = 0;
    for (auto length : layer_lengths) {
        auto builder = memory->buildBindings(*symbols, length + 1);
        for (size_t i = 0; i < length; ++i) {
            auto & a = attrs[offset + i];
            builder.insert(names[a.name], reinterpret_cast<Value *>(uintptr_t(a.value) * 16));
        }
        offset += length;
        if (top)
            builder.layerOnTopOf(*top);
        top = builder.finish();
    }
    return top;
}

static AttrPlain plain(const Attr & a)
{
    return AttrPlain{
        uint32_t(std::ranges::find(names, a.name) - names.begin()), uint32_t(reinterpret_cast<uintptr_t>(a.value) / 16)};
}

//VC: one opcode byte is operation * 2 + register; every operation reports what it saw
rust::Vec<AttrPlain> run_iterator_script(
    rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths, rust::Slice<const uint8_t> script)
{
    using Iterator = Bindings::iterator;
    auto & bindings = *build(attrs, layer_lengths);
    rust::Vec<AttrPlain> seen;
    Iterator registers[2] = {bindings.begin(), bindings.begin()};
    auto observe = [&](const Iterator & iterator) {
        seen.push_back(iterator == Iterator() ? AttrPlain{end_marker, 0} : plain(*iterator));
    };
    auto flag = [&](bool value) { seen.push_back(AttrPlain{flag_marker, value}); };
    for (auto opcode : script) {
        auto & self = registers[opcode & 1];
        auto & other = registers[1 - (opcode & 1)];
        switch (opcode >> 1) {
        case 0: //VC: reset both to begin
            self = bindings.begin();
            other = bindings.begin();
            break;
        case 1: { //VC: pre-increment returns the iterator itself
            auto & returned = ++self;
            flag(&returned == &self);
            observe(self);
            break;
        }
        case 2: { //VC: post-increment returns the old position; references survive the increment
            const Attr & before = *self;
            Iterator old = self++;
            observe(old);
            flag(&*old == &before && old.operator->() == &before);
            observe(self);
            break;
        }
        case 3: //VC: copy assignment
            other = self;
            break;
        case 4: { //VC: copy construction, then swap it in
            Iterator copy(self);
            std::swap(copy, other);
            break;
        }
        case 5: { //VC: move away and back
            Iterator moved(std::move(self));
            self = std::move(moved);
            break;
        }
        case 6: //VC: compare the registers with each other and with both spellings of end
            flag(self == other);
            flag(!(self != other));
            flag(self == Iterator());
            flag(bindings.end() == self);
            break;
        case 7: { //VC: `*it++` as standard algorithms write it, and advancing a discarded copy
            Iterator copy = self;
            seen.push_back(plain(*copy++));
            observe(copy);
            observe(self);
            break;
        }
        case 8: //VC: the standard's own walk
            flag(std::ranges::distance(bindings) == bindings.size());
            flag(std::ranges::is_sorted(bindings, std::less<>(), &Attr::name));
            flag(std::ranges::adjacent_find(bindings, std::equal_to<>(), &Attr::name) == bindings.end());
            break;
        case 9:
            std::swap(self, other);
            break;
        }
    }
    return seen;
}

uint32_t bindings_size(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths)
{
    return build(attrs, layer_lengths)->size();
}

//VC: a fresh evaluator now and then, because parsed sources and positions are kept for its whole life
static EvalState & current_state()
{
    if (!*state || ++evaluations_since_reset >= evaluations_per_state) {
        evaluations_since_reset = 0;
        state->reset();
        *state = std::allocate_shared<EvalState>(
            traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr);
        //VC: intern in an order that differs from the alphabet, so symbol order and name order disagree
        for (auto name : {"d", "a", "c", "e", "b"})
            (*state)->symbols.create(name);
    }
    return **state;
}

UpdateReport evaluate_update(rust::Str source, uint32_t threshold)
{
    auto & evaluator = current_state();
    eval_settings->bindingsUpdateLayerRhsSizeThreshold = threshold;
    try {
        auto * expression = evaluator.parseExprFromString(std::string(source), evaluator.rootPath(CanonPath::root));
        auto * result = evaluator.allocValue();
        evaluator.eval(expression, *result);
        auto * set = result->listView()[0];
        evaluator.forceAttrs(*set, noPos, "");
        auto & bindings = *set->attrs();
        UpdateReport report{};
        report.size = bindings.size();
        report.layer_count = reveal_layer_count(bindings);
        report.is_full = bindings.isLayerListFull();
        report.is_layered = bindings.isLayered();
        for (auto & attr : bindings) {
            evaluator.forceValue(*attr.value, noPos);
            report.attrs.push_back(EvaluatedAttr{
                std::string(evaluator.symbols[attr.name]),
                uint32_t(attr.value->integer().value),
                uint32_t(evaluator.positions[attr.pos].line)});
        }
        report.is_sorted = std::ranges::is_sorted(bindings, std::less<>(), &Attr::name);
        auto * checks = result->listView()[1];
        evaluator.forceValueDeep(*checks);
        std::ostringstream out;
        printValue(evaluator, out, *checks, PrintOptions{.force = true, .derivationPaths = false, .trackRepeated = false});
        report.checks = out.str();
        return report;
    } catch (BaseError & error) {
        throw std::runtime_error(filterANSIEscapes(error.info().msg.str(), true));
    }
}
