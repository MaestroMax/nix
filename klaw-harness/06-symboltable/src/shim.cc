//VC: everything symbol-table.hh depends on is included first, so only its own explicit private: sections open up
#include <boost/unordered/concurrent_flat_set.hpp>
#include <boost/unordered/unordered_flat_set.hpp>
#include <memory_resource>
#include "nix/expr/value.hh"
#include "nix/expr/static-string-data.hh"
#include "nix/util/chunked-vector.hh"
#include "nix/util/bump-memory-resource.hh"
#include "nix/util/error.hh"
#define private public
#include "nix/expr/symbol-table.hh"
#undef private
#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include <set>
#include <sys/mman.h>

using namespace nix;

void nix_init()
{
    initLibUtil();
    initGC();
}

uint32_t hash_growth_threshold()
{
    static uint32_t threshold = SymbolTable(StaticSymbolTable{}).symbols.max_load();
    return threshold;
}

static std::string_view as_view(rust::Slice<const uint8_t> text)
{
    return {reinterpret_cast<const char *>(text.data()), text.size()};
}

uint64_t string_hash(rust::Slice<const uint8_t> text)
{
    return boost::hash<std::string_view>{}(as_view(text));
}

static std::string prefill_text(uint32_t index)
{
    return "prefill-" + std::to_string(index);
}

rust::Vec<uint8_t> prefill_name(uint32_t index)
{
    rust::Vec<uint8_t> out;
    for (char byte : prefill_text(index))
        out.push_back(uint8_t(byte));
    return out;
}

static void append(rust::Vec<uint8_t> & bytes, rust::Vec<uint32_t> & lengths, std::string_view text)
{
    std::copy(text.begin(), text.end(), std::back_inserter(bytes));
    lengths.push_back(text.size());
}

//VC: one lazily mapped, all-zero region; it is only ever read, so it costs page tables and no memory
static std::string_view rejected_string()
{
    static constexpr size_t length = std::numeric_limits<uint32_t>::max();
    static void * region = mmap(nullptr, length, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    return {static_cast<const char *>(region), length};
}

static TableReport replay(
    const StaticSymbolTable & static_symbols,
    uint32_t prefilled_size,
    std::optional<uint32_t> rejected_at,
    rust::Slice<const uint8_t> bytes,
    rust::Slice<const uint32_t> lengths)
{
    TableReport report{};
    SymbolTable table(static_symbols);
    report.static_count = table.size();
    for (uint32_t index = table.size(); index < prefilled_size; ++index)
        if (table.create(prefill_text(index)).getId() != index + 1)
            ++report.prefill_mismatches;
    report.prefilled_count = table.size();

    std::vector<Symbol> created;
    std::vector<const Value *> value_addresses;
    std::vector<const char *> text_addresses;
    size_t offset = 0;
    auto reject_if_due = [&](size_t position) {
        if (rejected_at != position)
            return;
        try {
            table.create(rejected_string());
        } catch (Error &) {
            ++report.rejections;
        }
    };
    for (size_t position = 0; position < lengths.size(); ++position) {
        reject_if_due(position);
        //VC: intern from a private buffer that is overwritten afterwards, so a table that aliases its input is caught
        std::vector<char> buffer(bytes.data() + offset, bytes.data() + offset + lengths[position]);
        offset += lengths[position];
        auto symbol = table.create(std::string_view(buffer.data(), buffer.size()));
        std::fill(buffer.begin(), buffer.end(), '#');
        created.push_back(symbol);
        value_addresses.push_back(table[symbol].valuePtr());
        text_addresses.push_back(table[symbol].c_str());
    }
    reject_if_due(lengths.size());

    for (size_t position = 0; position < created.size(); ++position) {
        auto text = table[created[position]];
        report.ids.push_back(created[position].getId());
        append(report.resolved_bytes, report.resolved_lengths, text);
        report.address_stable.push_back(
            text.valuePtr() == value_addresses[position] && text.c_str() == text_addresses[position]);
        report.nul_terminated.push_back(text.c_str()[text.size()] == '\0');
        report.reported_empty.push_back(text.empty());
        report.size_matches_view.push_back(text.size() == std::string_view(text).size());
        report.converts_back.push_back(Symbol(text) == created[position]);
    }
    auto resolved = table.resolve(created);
    for (size_t position = 0; position < created.size(); ++position)
        if (resolved[position].valuePtr() != table[created[position]].valuePtr())
            ++report.resolve_mismatches;

    report.size = table.size();
    report.hash_table_size = table.symbols.size();
    report.hash_table_grew = table.symbols.max_load() != hash_growth_threshold();
    report.total_size = table.totalSize();
    uint32_t dump_position = 0;
    table.dump([&](SymbolStr text) {
        if (dump_position < report.static_count) {
            append(report.static_bytes, report.static_lengths, text);
        } else if (dump_position < report.prefilled_count) {
            if (std::string_view(text) != prefill_text(dump_position))
                ++report.prefill_mismatches;
            report.prefill_total_size += text.size();
        } else {
            append(report.dumped_bytes, report.dumped_lengths, text);
        }
        ++dump_position;
    });
    report.dump_count = dump_position;
    return report;
}

TableReport table_replay(
    bool with_static_symbols, uint32_t prefilled_size, rust::Slice<const uint8_t> bytes, rust::Slice<const uint32_t> lengths)
{
    static const StaticSymbolTable real_static_symbols = StaticEvalSymbols::staticSymbolTable();
    static const StaticSymbolTable no_static_symbols{};
    return replay(
        with_static_symbols ? real_static_symbols : no_static_symbols, prefilled_size, std::nullopt, bytes, lengths);
}

TableReport table_replay_with_rejected_string(
    uint32_t rejected_at, rust::Slice<const uint8_t> bytes, rust::Slice<const uint32_t> lengths)
{
    return replay(StaticSymbolTable{}, 0, rejected_at, bytes, lengths);
}

TableReport static_symbols_report()
{
    return table_replay(true, 0, {}, {});
}

//VC: element that records its own construction and destruction by address
struct Tracked
{
    static inline std::set<const Tracked *> alive;
    static inline uint32_t bad_destructions = 0;
    uint64_t value;

    explicit Tracked(uint8_t value)
        : value(value)
    {
        if (value == 255)
            throw std::runtime_error("element constructor failed");
        alive.insert(this);
    }

    ~Tracked()
    {
        if (!alive.erase(this))
            ++bad_destructions;
    }
};

template<size_t ChunkSize, size_t MaxChunks>
static VectorReport vector_replay_shape(rust::Slice<const uint8_t> values)
{
    VectorReport report{};
    Tracked::alive.clear();
    Tracked::bad_destructions = 0;
    {
        ChunkedVector<Tracked, ChunkSize, MaxChunks> vector;
        std::vector<const Tracked *> addresses;
        std::vector<uint32_t> indices;
        for (auto value : values) {
            try {
                auto [element, index] = vector.add(value);
                addresses.push_back(&element);
                indices.push_back(index);
            } catch (std::runtime_error &) {
            }
        }
        report.size = vector.size();
        report.address_stable = true;
        for (size_t position = 0; position < indices.size(); ++position) {
            report.indices.push_back(indices[position]);
            report.read_back.push_back(vector[indices[position]].value);
            report.address_stable &= &vector[indices[position]] == addresses[position];
        }
        vector.forEach([&](const Tracked & element) {
            if (Tracked::alive.contains(&element))
                report.visited.push_back(element.value);
            else
                ++report.unconstructed_visits;
        });
    }
    report.never_destroyed = Tracked::alive.size();
    report.bad_destructions = Tracked::bad_destructions;
    return report;
}

VectorReport vector_replay(uint32_t shape, rust::Slice<const uint8_t> values)
{
    switch (shape) {
    case 0:
        return vector_replay_shape<1, 6>(values);
    case 1:
        return vector_replay_shape<2, 3>(values);
    case 2:
        return vector_replay_shape<3, 2>(values);
    default:
        return vector_replay_shape<4, 2>(values);
    }
}
