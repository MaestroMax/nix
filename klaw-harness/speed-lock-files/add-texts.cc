//VC: usage: add-texts STORE_ROOT COUNT ; adds COUNT new texts to a new local store, then adds them again, and prints CPU and wall seconds
#include "nix/store/globals.hh"
#include "nix/store/store-api.hh"
#include "nix/store/store-open.hh"
#include "nix/util/serialise.hh"
#include <chrono>
#include <iostream>
#include <sys/resource.h>

using namespace nix;

//VC: user and system seconds used by this process
static double cpuSeconds()
{
    rusage usage;
    getrusage(RUSAGE_SELF, &usage);
    return usage.ru_utime.tv_sec + usage.ru_stime.tv_sec + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) / 1e6;
}

int main(int, char ** arguments)
{
    initLibStore(false);
    auto store = openStore("local?root=" + std::string(arguments[1]));
    int count = std::stoi(arguments[2]);
    std::string padding(2000, 'x');
    for (auto pass : {"new", "again"}) {
        auto cpu = cpuSeconds();
        auto start = std::chrono::steady_clock::now();
        for (int i = 0; i < count; ++i) {
            StringSource source{std::to_string(i) + padding};
            store->addToStoreFromDump(
                source, "example", FileSerialisationMethod::Flat, ContentAddressMethod::Raw::Text, HashAlgorithm::SHA256);
        }
        std::chrono::duration<double> wall = std::chrono::steady_clock::now() - start;
        std::cout << pass << " " << cpuSeconds() - cpu << " " << wall.count() << std::endl;
    }
}
