#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include <cstring>

using namespace nix;

static EvalMemory * memory;

//VC: the collector sees the pointers of live blocks only through this table
static constexpr size_t table_size = 8192;
static void ** table;

void nix_init()
{
    initGC();
    memory = new EvalMemory;
    table = (void **) GC_MALLOC_UNCOLLECTABLE(table_size * sizeof(void *));
}

struct Request
{
    void * address;
    size_t size;
};

//VC: one allocation through the function the evaluator uses for this kind of object
[[gnu::noinline]] static Request allocate(uint8_t kind)
{
    switch (kind) {
    case 0: return {memory->allocValue(), sizeof(Value)};
    case 1: return {&memory->allocEnv(1), 16};
    case 2: return {&memory->allocEnv(3), 32};
    case 3: return {memory->allocBytes(40), 40};
    case 4: return {memory->allocBytes(256), 256};
    default: return {memory->allocBytes(257), 257};
    }
}

[[gnu::noinline]] static bool holds_only(const void * address, size_t size, uint8_t expected)
{
    auto bytes = (const uint8_t *) address;
    for (size_t i = 0; i < size; i++)
        if (bytes[i] != expected)
            return false;
    return true;
}

//VC: actions: 0 allocate, 1 drop every block of this kind, 2 collect
Replay replay_allocations(rust::Slice<const Step> steps)
{
    Replay result{};
    std::memset(table, 0, table_size * sizeof(void *));
    size_t used = 0;
    uint8_t position = 0;
    for (auto & step : steps) {
        position++;
        if (step.action == 0)
            for (uint32_t i = 0; i < step.count; i++) {
                auto request = allocate(step.kind);
                bool zeroed = holds_only(request.address, request.size, 0);
                std::memset(request.address, 0xA0 + position, request.size);
                table[used++] = request.address;
                result.blocks.push_back(
                    {(uint64_t) request.address, (uint32_t) request.size, step.kind, position, 0, zeroed, true});
            }
        else if (step.action == 1) {
            for (size_t i = 0; i < used; i++)
                if (result.blocks[i].kind == step.kind && !result.blocks[i].dropped_at) {
                    result.blocks[i].dropped_at = position;
                    table[i] = nullptr;
                }
        } else
            GC_gcollect();
    }
    for (size_t i = 0; i < used; i++) {
        auto & block = result.blocks[i];
        if (!block.dropped_at)
            block.intact = holds_only(table[i], block.size, 0xA0 + block.allocated_at);
    }
    return result;
}
