#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/attr-set.hh"

#include <bit>
#include <csignal>
#include <fcntl.h>
#include <sys/wait.h>
#include <unistd.h>

using namespace nix;

static EvalMemory * memory;
static SymbolTable * symbols;
static std::vector<Symbol> names;

//VC: explicit instantiation may name private members, so the header does not need editing to observe them
template<typename Tag, auto Member>
struct PrivateAccess
{
    friend auto access(Tag)
    {
        return Member;
    }
};
struct BuilderBindingsTag
{
    friend auto access(BuilderBindingsTag);
};
struct OwnCountTag
{
    friend auto access(OwnCountTag);
};
struct BaseLayerTag
{
    friend auto access(BaseLayerTag);
};
template struct PrivateAccess<BuilderBindingsTag, &BindingsBuilder::bindings>;
template struct PrivateAccess<OwnCountTag, &Bindings::numAttrs>;
template struct PrivateAccess<BaseLayerTag, &Bindings::baseLayer>;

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

//VC: a value that remembers which insertion made it
static Value * make_value(uint32_t id)
{
    auto * value = memory->allocValue();
    value->mkInt(NixInt::Inner(id));
    return value;
}

//VC: the position carries the same id as the value, so mixing up two attributes shows in either
static PosIdx make_position(uint32_t id)
{
    return std::bit_cast<PosIdx>(id);
}

//VC: attribute to plain data; id 0 means that value and position disagree
static EntryPlain read_entry(const Attr & attr)
{
    auto name = uint32_t(std::ranges::find(names, attr.name) - names.begin());
    auto id = attr.value ? uint32_t(attr.value->integer().value) : 0;
    return EntryPlain{name, attr.pos == make_position(id) ? id : 0};
}

//VC: raw contents of one layer, bypassing the iterator
static rust::Vec<EntryPlain> read_own_entries(const Bindings & bindings)
{
    rust::Vec<EntryPlain> out;
    auto * first = reinterpret_cast<const Attr *>(&bindings + 1);
    for (uint32_t i = 0; i < bindings.*access(OwnCountTag{}); ++i)
        out.push_back(read_entry(first[i]));
    return out;
}

//VC: build the chain bottom first; ids are layer * 10 + position + 1
static const Bindings * build_chain(rust::Slice<const LayerPlain> chain)
{
    const Bindings * top = nullptr;
    uint32_t layer_index = 0;
    for (auto & layer : chain) {
        auto builder = memory->buildBindings(*symbols, layer.capacity);
        if (top)
            builder.layerOnTopOf(*top);
        uint32_t position = 0;
        for (auto name : layer.names) {
            auto id = layer_index * 10 + ++position;
            builder.insert(names.at(name), make_value(id), make_position(id));
        }
        top = builder.finish();
        ++layer_index;
    }
    return top;
}

//VC: everything a user of finished Bindings can observe, plus the raw layers
static void read_finished(Reading & reading, const Bindings & bindings, bool index_too)
{
    reading.finished = true;
    reading.size = bindings.size();
    reading.empty = bindings.empty();
    reading.layered = bindings.isLayered();
    for (auto & attr : bindings)
        reading.iterated.push_back(read_entry(attr));
    for (auto & name : names) {
        auto * found = bindings.get(name);
        reading.looked_up.push_back(found ? int64_t(read_entry(*found).id) : -1);
    }
    if (index_too && !bindings.isLayered())
        for (uint32_t i = 0; i < bindings.size(); ++i)
            reading.indexed.push_back(read_entry(bindings[i]));
    for (auto * layer = &bindings; layer; layer = layer->*access(BaseLayerTag{}))
        reading.layers.push_back(LayerReading{read_own_entries(*layer)});
}

Reading bindings_apply(rust::Slice<const LayerPlain> chain, const BuilderPlain & plain, const EventPlain & event)
{
    Reading reading{};
    auto * top = build_chain(chain);

    if (event.kind == EventKind::AppendAndSort) {
        //VC: this is how EvalState::addConstant, addPrimOp and createBaseEnv fill `builtins`
        auto * open = const_cast<Bindings *>(top);
        open->push_back(Attr(names.at(event.name), make_value(event.id), make_position(event.id)));
        open->sort();
        read_finished(reading, *open, true);
        return reading;
    }

    auto builder =
        memory->buildBindings(*symbols, event.kind == EventKind::New ? event.capacity : plain.capacity);
    if (event.kind != EventKind::New) {
        if (plain.layered)
            builder.layerOnTopOf(*top);
        uint32_t position = 0;
        for (auto name : plain.names) {
            auto id = 100 + ++position;
            builder.insert(names.at(name), make_value(id), make_position(id));
        }
    }

    auto name = names.at(event.name);
    auto position = make_position(event.id);
    switch (event.kind) {
    case EventKind::Insert:
        builder.insert(name, make_value(event.id), position);
        break;
    case EventKind::AllocBySymbol:
        builder.alloc(name, position).mkInt(NixInt::Inner(event.id));
        break;
    case EventKind::AllocByName:
        builder.alloc("n" + std::to_string(event.name), position).mkInt(NixInt::Inner(event.id));
        break;
    case EventKind::LayerOnTopOf:
        builder.layerOnTopOf(*top);
        break;
    case EventKind::Grow:
        builder.grow(memory->buildBindings(*symbols, event.capacity));
        break;
    case EventKind::Finish:
        read_finished(reading, *builder.finish(), true);
        return reading;
    case EventKind::AlreadySorted:
        read_finished(reading, *builder.alreadySorted(), true);
        return reading;
    default:
        break;
    }

    auto * open = builder.*access(BuilderBindingsTag{});
    reading.capacity = builder.capacity();
    reading.layered = open->*access(BaseLayerTag{}) != nullptr;
    reading.layers.push_back(LayerReading{read_own_entries(*open)});
    return reading;
}

int32_t bindings_apply_in_child(
    rust::Slice<const LayerPlain> chain, const BuilderPlain & builder, const EventPlain & event)
{
    auto child = fork();
    if (child == 0) {
        for (auto signal_number : {SIGABRT, SIGSEGV, SIGBUS})
            signal(signal_number, SIG_DFL);
        auto null = open("/dev/null", O_WRONLY);
        dup2(null, 2);
        alarm(10);
        bindings_apply(chain, builder, event);
        _exit(0);
    }
    int status = 0;
    waitpid(child, &status, 0);
    return WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status);
}
