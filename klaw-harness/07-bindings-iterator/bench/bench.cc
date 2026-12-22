#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/attr-set.hh"
#include <chrono>
#include <random>

using namespace nix;

//VC: base of `base_size` names with `top_layers` small layers of `top_size` names on top
static const Bindings * make_set(EvalMemory & memory, SymbolTable & symbols, std::vector<Symbol> & names, size_t base_size, size_t top_layers, size_t top_size, std::mt19937 & random)
{
    auto pick = [&](size_t count, size_t universe) {
        auto builder = memory.buildBindings(symbols, count);
        std::vector<size_t> all(universe);
        std::iota(all.begin(), all.end(), 0);
        std::shuffle(all.begin(), all.end(), random);
        for (size_t i = 0; i < count; i++)
            builder.insert(names[all[i]], nullptr);
        return builder;
    };
    size_t universe = base_size + base_size / 4 + top_size;
    auto base = pick(base_size, universe);
    const Bindings * set = base.finish();
    for (size_t i = 0; i < top_layers; i++) {
        auto top = pick(top_size, universe);
        top.layerOnTopOf(*set);
        set = top.finish();
    }
    return set;
}

[[gnu::noinline]] static uint64_t walk(const Bindings & set)
{
    uint64_t sum = 0;
    for (auto & attr : set)
        sum += attr.name.getId();
    return sum;
}

//VC: the copy loop of ExprOpUpdate::eval without the allocation
[[gnu::noinline]] static uint64_t merge(const Bindings & left, const Bindings & right, Attr * out)
{
    auto start = out;
    auto i = left.begin();
    auto j = right.begin();
    while (i != left.end() && j != right.end()) {
        if (i->name == j->name) {
            *out++ = *j;
            ++i;
            ++j;
        } else if (i->name < j->name) {
            *out++ = *i;
            ++i;
        } else {
            *out++ = *j;
            ++j;
        }
    }
    for (; i != left.end(); ++i)
        *out++ = *i;
    for (; j != right.end(); ++j)
        *out++ = *j;
    return out - start;
}

int main(int argc, char ** argv)
{
    initGC();
    EvalMemory memory;
    SymbolTable symbols(StaticEvalSymbols::staticSymbolTable());
    std::vector<Symbol> names;
    for (int i = 0; i < 40000; i++)
        names.push_back(symbols.create("name" + std::to_string(i)));
    std::vector<Attr> out(80000);
    bool once = argc > 1;
    struct Case { const char * name; size_t base, layers, top; };
    //VC: 41 + 7x3 matches the measured average of full-chain copies (48 unique names, 8 layers)
    for (auto c : {Case{"flat 48", 48, 0, 0}, Case{"2 layers 48+3", 48, 1, 3}, Case{"4 layers 45+3x3", 45, 3, 3}, Case{"8 layers 41+7x3", 41, 7, 3}, Case{"8 layers 4+7x4", 4, 7, 4}, Case{"2 layers 20000+16", 20000, 1, 16}, Case{"8 layers 20000+7x16", 20000, 7, 16}}) {
        std::mt19937 random(42);
        constexpr int set_count = 32;
        std::vector<const Bindings *> sets;
        size_t elements = 0;
        for (int i = 0; i < set_count; i++) {
            sets.push_back(make_set(memory, symbols, names, c.base, c.layers, c.top, random));
            elements += sets.back()->size();
        }
        auto small = make_set(memory, symbols, names, 3, 0, 0, random);
        double best_walk = 1e9, best_merge = 1e9;
        uint64_t sink = 0;
        int repeats = once ? 1 : c.base > 1000 ? 60 : 4000;
        for (int r = 0; r < repeats; r++) {
            auto t0 = std::chrono::steady_clock::now();
            for (auto set : sets) sink += walk(*set);
            auto t1 = std::chrono::steady_clock::now();
            for (auto set : sets) sink += merge(*set, *small, out.data());
            auto t2 = std::chrono::steady_clock::now();
            best_walk = std::min(best_walk, std::chrono::duration<double, std::nano>(t1 - t0).count() / elements);
            best_merge = std::min(best_merge, std::chrono::duration<double, std::nano>(t2 - t1).count() / elements);
        }
        printf("%-22s walk %6.2f ns/attr   merge %6.2f ns/attr   checksum %lu\n", c.name, best_walk, best_merge, (unsigned long) (sink / repeats));
    }
}
