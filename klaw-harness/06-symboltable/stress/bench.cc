//VC: single-threaded cost of SymbolTable::create and of constructing a SymbolTable
#include "nix/expr/eval.hh"
#include <boost/unordered/unordered_flat_set.hpp>
#include <chrono>
#include <iostream>
#include <random>

using namespace nix;
using Clock = std::chrono::steady_clock;

//VC: same transparent lookup as SymbolTable, without any locking
struct UnlockedTable
{
    std::pmr::synchronized_pool_resource fallback;
    BumpMemoryResource buffer{BumpMemoryResource::defaultReserveSize, &fallback};
    struct Entry
    {
        const StringData * text;
        uint32_t index;
    };
    std::vector<Entry> entries;
    struct Hash
    {
        using is_transparent = void;
        using is_avalanching = std::true_type;
        std::size_t operator()(const Entry * entry) const { return boost::hash<std::string_view>{}(entry->text->view()); }
        std::size_t operator()(std::string_view text) const { return boost::hash<std::string_view>{}(text); }
    };
    struct Equal
    {
        using is_transparent = void;
        bool operator()(const Entry * left, const Entry * right) const { return left == right; }
        bool operator()(const Entry * left, std::string_view right) const { return left->text->view() == right; }
        bool operator()(std::string_view left, const Entry * right) const { return right->text->view() == left; }
    };
    boost::unordered_flat_set<const Entry *, Hash, Equal> set{65536};

    UnlockedTable() { entries.reserve(1 << 20); }

    [[gnu::noinline]] uint32_t create(std::string_view text)
    {
        if (auto found = set.find(text); found != set.end()) [[likely]]
            return (*found)->index;
        auto & entry = entries.emplace_back(&StringData::make(buffer, text), uint32_t(entries.size()));
        set.insert(&entry);
        return entry.index;
    }
};

[[gnu::noinline]] static uint32_t create_symbol(SymbolTable & table, std::string_view text)
{
    return table.create(text).getId();
}

//VC: median nanoseconds per call over several passes
template<typename Function>
static double nanoseconds_per_call(size_t calls, Function function)
{
    std::vector<double> samples;
    for (int pass = 0; pass < 15; ++pass) {
        auto started = Clock::now();
        function();
        samples.push_back(std::chrono::duration<double, std::nano>(Clock::now() - started).count() / calls);
    }
    std::ranges::sort(samples);
    return samples[samples.size() / 2];
}

int main()
{
    std::vector<std::string> texts;
    for (uint32_t index = 0; index < 93850; ++index)
        texts.push_back("name" + std::to_string(index * 2654435761u));
    std::mt19937 generator(1);
    uint64_t sink = 0;
    for (double popular_share : {0.0, 0.9}) {
        std::vector<std::string_view> lookups;
        std::uniform_real_distribution<double> unit(0, 1);
        for (int position = 0; position < 1000000; ++position)
            lookups.push_back(texts[generator() % (unit(generator) < popular_share ? 1000 : texts.size())]);
        SymbolTable table{StaticSymbolTable{}};
        UnlockedTable unlocked;
        for (auto & text : texts) {
            create_symbol(table, text);
            unlocked.create(text);
        }
        std::cout << "hit path, " << popular_share * 100 << "% of lookups in 1000 popular names: SymbolTable "
                  << nanoseconds_per_call(lookups.size(), [&] { for (auto text : lookups) sink += create_symbol(table, text); })
                  << " ns, unlocked table "
                  << nanoseconds_per_call(lookups.size(), [&] { for (auto text : lookups) sink += unlocked.create(text); })
                  << " ns\n";
    }
    std::cout << "SymbolTable constructor and destructor " << nanoseconds_per_call(1, [&] {
        SymbolTable table{StaticEvalSymbols::staticSymbolTable()};
        sink += table.size();
    }) / 1000 << " us\n";
    std::cout << "sink " << sink % 10 << ", sizeof(SymbolValue) " << sizeof(SymbolValue) << "\n";
}
