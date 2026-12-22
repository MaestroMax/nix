#include "nix/expr/eval.hh"
#include "nix/expr/attr-set.hh"

#include <chrono>
#include <cstdio>
#include <map>

using namespace nix;

namespace {
struct CopiedLookup
{
    std::vector<uint32_t> layers;
    uint32_t key;
};
struct Slot
{
    uint32_t name;
    uint32_t position;
    void * value;
};
uint64_t call_count, hit_count, probed_layers, probed_comparisons, chain_layers_histogram[9], hit_layer_histogram[9];
std::map<std::pair<const void *, uint32_t>, uint32_t> layer_ids;
std::vector<std::vector<Slot>> copied_layers;
std::vector<CopiedLookup> samples;
volatile uint64_t sink;

//VC: what gcc makes of std::lower_bound today: a loop with an unpredictable branch
[[gnu::noinline]] const Slot * search_branching(const Slot * first, size_t count, uint32_t key)
{
    auto last = first + count;
    auto found = std::lower_bound(first, last, key, [](const Slot & slot, uint32_t wanted) { return slot.name < wanted; });
    return found != last && found->name == key ? found : nullptr;
}

//VC: the same search, with the comparison turned into address arithmetic
[[gnu::noinline]] const Slot * search_branchless(const Slot * first, size_t count, uint32_t key)
{
    if (!count)
        return nullptr;
    while (count > 1) {
        size_t half = count / 2;
        first += -size_t(first[half - 1].name < key) & half;
        count -= half;
    }
    return first->name == key ? first : nullptr;
}

template<auto Search>
double nanoseconds_per_lookup()
{
    double best = 1e9;
    for (int round = 0; round < 15; ++round) {
        uint64_t total = 0;
        auto started = std::chrono::steady_clock::now();
        for (auto & sample : samples)
            for (auto layer : sample.layers) {
                auto & slots = copied_layers[layer];
                if (auto * found = Search(slots.data(), slots.size(), sample.key)) {
                    total += found->position;
                    break;
                }
            }
        std::chrono::duration<double, std::nano> elapsed = std::chrono::steady_clock::now() - started;
        sink = total;
        best = std::min(best, elapsed.count() / samples.size());
    }
    return best;
}

struct Printer
{
    ~Printer()
    {
        auto * out = fopen(getenv("LOOKUP_REPORT"), "a");
        fprintf(out, "lookups %lu, found %.1f%%, layers searched per lookup %.3f, comparisons per lookup %.2f\n", call_count,
            100.0 * hit_count / call_count, double(probed_layers) / call_count, double(probed_comparisons) / call_count);
        fprintf(out, "chain length share:");
        for (int i = 1; i <= 8; ++i)
            fprintf(out, " %d:%.1f%%", i, 100.0 * chain_layers_histogram[i] / call_count);
        fprintf(out, "\nlayer of the hit:");
        for (int i = 1; i <= 8; ++i)
            fprintf(out, " %d:%.1f%%", i, 100.0 * hit_layer_histogram[i] / call_count);
        fprintf(out, "\nsamples %zu, distinct layers %zu\n", samples.size(), copied_layers.size());
        fprintf(out, "branching  %.2f ns per lookup\n", nanoseconds_per_lookup<search_branching>());
        fprintf(out, "branchless %.2f ns per lookup\n", nanoseconds_per_lookup<search_branchless>());
        fclose(out);
    }
} printer;
}

namespace nix {
//VC: count every lookup, and copy one in 61 (with all layers of its chain) for the replay at exit
void record_lookup(const Bindings & bindings, Symbol name) noexcept
{
    ++call_count;
    int depth = 0;
    int hit_depth = 0;
    bool sampled = call_count % 61 == 0;
    CopiedLookup sample{.key = name.getId()};
    for (auto * layer = &bindings; layer; layer = layer->baseLayer) {
        ++depth;
        if (sampled) {
            auto [entry, fresh] = layer_ids.try_emplace({layer, layer->numAttrs}, copied_layers.size());
            if (!fresh && layer->numAttrs
                && copied_layers[entry->second].front().name != layer->attrs[0].name.getId()) {
                entry->second = copied_layers.size();
                fresh = true;
            }
            if (fresh) {
                auto & slots = copied_layers.emplace_back();
                for (uint32_t i = 0; i < layer->numAttrs; ++i)
                    slots.push_back({layer->attrs[i].name.getId(), i, nullptr});
            }
            sample.layers.push_back(entry->second);
        }
        if (hit_depth)
            continue;
        ++probed_layers;
        size_t count = layer->numAttrs;
        const Attr * first = layer->attrs;
        while (count > 0) {
            ++probed_comparisons;
            auto half = count / 2;
            if (first[half].name < name) {
                first += half + 1;
                count -= half + 1;
            } else
                count = half;
        }
        if (first != layer->attrs + layer->numAttrs && first->name == name)
            hit_depth = depth;
    }
    ++chain_layers_histogram[depth];
    if (hit_depth) {
        ++hit_count;
        ++hit_layer_histogram[hit_depth];
    }
    if (sampled)
        samples.push_back(std::move(sample));
}
}

const Attr * (Bindings::*volatile force_emission)(Symbol) const noexcept = &Bindings::get;
