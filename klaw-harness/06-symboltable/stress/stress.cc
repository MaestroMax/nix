//VC: NOT a klaw result: a plain C++ thread stress test of the real SymbolTable header
#include "nix/expr/symbol-table.hh"
#include <barrier>
#include <iostream>
#include <random>
#include <set>
#include <thread>

#ifndef PUBLISH_ORDER
#  define PUBLISH_ORDER std::memory_order_release
#endif

using namespace nix;

//VC: string i of the shared workload; every seventh one carries an embedded NUL
static std::string workload_text(uint32_t index)
{
    auto text = "stress-" + std::to_string(index);
    if (index % 7 == 0)
        text.insert(6, 1, '\0');
    return text;
}

int main(int argument_count, char ** arguments)
{
    const uint32_t string_count = argument_count > 1 ? std::stoul(arguments[1]) : 150000;
    const uint32_t thread_count = argument_count > 2 ? std::stoul(arguments[2]) : 8;
    const uint32_t round_count = argument_count > 3 ? std::stoul(arguments[3]) : 10;
    std::vector<std::string> texts;
    for (uint32_t index = 0; index < string_count; ++index)
        texts.push_back(workload_text(index));

    uint64_t failures = 0;
    for (uint32_t round = 0; round < round_count; ++round) {
        SymbolTable table{StaticSymbolTable{}};
        std::vector<std::vector<uint32_t>> ids(thread_count, std::vector<uint32_t>(string_count));
        //VC: symbols handed from the first interner to every other thread through a release store
        std::vector<std::atomic<uint32_t>> published(string_count);
        std::atomic<uint64_t> bad_reads = 0;
        std::barrier start(thread_count);
        std::vector<std::thread> threads;
        for (uint32_t thread = 0; thread < thread_count; ++thread)
            threads.emplace_back([&, thread] {
                std::vector<uint32_t> order(string_count);
                std::iota(order.begin(), order.end(), 0);
                std::mt19937 generator(round * 100 + thread / 2);
                std::shuffle(order.begin(), order.end(), generator);
                start.arrive_and_wait();
                for (auto index : order) {
                    auto symbol = table.create(texts[index]);
                    ids[thread][index] = symbol.getId();
                    if (std::string_view(table[symbol]) != texts[index])
                        ++bad_reads;
                    published[index].store(symbol.getId(), PUBLISH_ORDER);
                    auto other = (index * 31u + 17u) % string_count;
                    if (auto id = published[other].load(std::memory_order_acquire)) {
                        if (std::string_view(table[std::bit_cast<Symbol>(id)]) != texts[other])
                            ++bad_reads;
                    }
                }
            });
        for (auto & thread : threads)
            thread.join();

        failures += bad_reads;
        for (uint32_t thread = 1; thread < thread_count; ++thread)
            failures += ids[thread] != ids[0];
        failures += std::set(ids[0].begin(), ids[0].end()).size() != string_count;
        failures += *std::ranges::max_element(ids[0]) != string_count;
        failures += table.size() != string_count;
        std::set<std::string> dumped;
        table.dump([&](std::string_view text) { dumped.emplace(text); });
        failures += dumped != std::set(texts.begin(), texts.end());
    }
    std::cout << (failures ? "FAIL " : "PASS ") << failures << " failures, " << round_count << " rounds, " << thread_count
              << " threads, " << string_count << " strings\n";
    return failures != 0;
}
