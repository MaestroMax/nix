#include <chrono>
#include <cstdio>
#include <memory_resource>
#include <optional>
#include <vector>

struct Expression;
//VC: the member layout of nix::ExprCall, once copying the argument vector (nixexpr.hh:610) and once moving it
template<bool moves>
struct CallNode
{
    void * table;
    Expression * function;
    std::optional<std::pmr::vector<Expression *>> arguments;
    unsigned int position;
    std::optional<unsigned int> end;
    CallNode(Expression * function, std::pmr::vector<Expression *> && given)
        : function(function)
        , arguments([&]() -> std::pmr::vector<Expression *> {
            if constexpr (moves) return std::move(given); else return given; }())
    {
    }
    void move_to(std::pmr::polymorphic_allocator<char> & allocator)
    {
        std::pmr::vector<Expression *> replacement{std::move(*arguments), allocator};
        arguments.emplace(std::move(replacement), allocator);
    }
};

//VC: build, extend by one argument, and move to the arena, as makeCall and bindVars do
template<bool moves>
double nanoseconds_per_call()
{
    constexpr size_t count = 2'000'000;
    std::pmr::monotonic_buffer_resource arena;
    std::pmr::polymorphic_allocator<char> allocator{&arena};
    std::vector<CallNode<moves> *> nodes;
    nodes.reserve(count);
    auto start = std::chrono::steady_clock::now();
    for (size_t index = 0; index < count; index++) {
        auto * node = allocator.new_object<CallNode<moves>>(nullptr, std::pmr::vector<Expression *>{nullptr});
        if (index % 2)
            node->arguments->push_back(nullptr);
        nodes.push_back(node);
    }
    for (auto * node : nodes)
        node->move_to(allocator);
    return std::chrono::duration<double, std::nano>(std::chrono::steady_clock::now() - start).count() / count;
}

int main()
{
    for (int round = 0; round < 3; round++)
        printf("copy %.1f ns, move %.1f ns per ExprCall; sizeof node %zu\n", nanoseconds_per_call<false>(), nanoseconds_per_call<true>(), sizeof(CallNode<false>));
}
