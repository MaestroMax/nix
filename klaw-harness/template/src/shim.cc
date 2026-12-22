#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/attr-set.hh"

using namespace nix;

static EvalMemory * memory;
static SymbolTable * symbols;
static std::vector<Symbol> names;

void nix_init()
{
    initLibUtil();
    initGC();
    memory = new EvalMemory();
    symbols = new SymbolTable(StaticEvalSymbols::staticSymbolTable());
    //VC: symbol ids grow in creation order, so names[i] < names[j] iff i < j
    for (int i = 0; i < 8; ++i)
        names.push_back(symbols->create("n" + std::to_string(i)));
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
            builder.insert(names.at(a.name), reinterpret_cast<Value *>(uintptr_t(a.value) * 16));
        }
        offset += length;
        if (top)
            builder.layerOnTopOf(*top);
        top = builder.finish();
    }
    return top;
}

static uint32_t value_id(const Attr & a) { return reinterpret_cast<uintptr_t>(a.value) / 16; }

static uint32_t name_id(const Attr & a) { return std::ranges::find(names, a.name) - names.begin(); }

rust::Vec<AttrPlain> bindings_iterate(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths)
{
    rust::Vec<AttrPlain> out;
    for (auto & a : *build(attrs, layer_lengths))
        out.push_back(AttrPlain{name_id(a), value_id(a)});
    return out;
}

rust::Vec<uint32_t> bindings_get(
    rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths, rust::Slice<const uint32_t> queried)
{
    auto * b = build(attrs, layer_lengths);
    rust::Vec<uint32_t> out;
    for (auto n : queried) {
        auto * found = b->get(names.at(n));
        out.push_back(found ? value_id(*found) : 0);
    }
    return out;
}

uint32_t bindings_size(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths)
{
    return build(attrs, layer_lengths)->size();
}
