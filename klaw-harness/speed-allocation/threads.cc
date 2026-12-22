//VC: not a klaw result: several threads allocate, collect and exit at the same time, with the evaluator's own allocator
//VC: usage: threads ROUNDS   exits with 1 if a new block is not zero, or a live block lost its contents
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include <gc/gc.h>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <thread>

using namespace nix;

static std::atomic<uint64_t> not_zeroed{0}, damaged{0}, allocated{0};

struct Node
{
    Node * next;
    uint64_t marker;
};

[[gnu::noinline]] static void work(uint64_t marker)
{
    EvalMemory memory;
    static constexpr size_t sizes[] = {16, 24, 40, 56, 136, 256, 257};
    for (size_t size : sizes) {
        //VC: the chain is reachable only from this thread's stack
        Node * volatile chain = nullptr;
        for (int i = 0; i < 20000; i++) {
            auto node = (Node *) memory.allocBytes(size);
            for (size_t byte = 0; byte < size; byte++)
                if (((char *) node)[byte]) {
                    not_zeroed++;
                    break;
                }
            node->marker = marker;
            if (i % 2 == 0) {
                node->next = chain;
                chain = node;
            }
            if (i % 10000 == 5000)
                GC_gcollect();
        }
        int length = 0;
        for (Node * node = chain; node; node = node->next, length++)
            if (node->marker != marker)
                damaged++;
        if (length != 10000)
            damaged++;
        allocated += 20000;
    }
}

int main(int count, char ** arguments)
{
    int rounds = count > 1 ? atoi(arguments[1]) : 5;
    initGC();
    for (int round = 0; round < rounds; round++) {
        std::thread threads[4];
        for (uint64_t i = 0; i < 4; i++)
            threads[i] = std::thread([=] {
                GC_stack_base base;
                GC_get_stack_base(&base);
                GC_register_my_thread(&base);
                work(round * 4 + i + 1);
                GC_unregister_my_thread();
            });
        for (auto & thread : threads)
            thread.join();
    }
    printf("blocks %lu  not zeroed %lu  damaged %lu\n", allocated.load(), not_zeroed.load(), damaged.load());
    return not_zeroed || damaged;
}
