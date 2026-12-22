//VC: LocalStore::createTempDirInStore against the garbage collector, and against a process without free descriptors
//VC: "collector" pauses two threads at chosen system calls; "descriptors" injects nothing
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/gc-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include "nix/util/signals.hh"
#include <dlfcn.h>
#include <future>
#include <iostream>
#include <sys/resource.h>
#include <thread>
using namespace nix;

static thread_local bool is_creator = false, is_collector = false;
static std::promise<void> created, checked, returned;
static bool pausing = false;

extern "C" int flock(int descriptor, int operation) noexcept
{
    static auto real = (int (*)(int, int)) dlsym(RTLD_NEXT, "flock");
    if (pausing && is_creator) {
        is_creator = false;
        created.set_value();
        checked.get_future().wait();
    }
    return real(descriptor, operation);
}

extern "C" int unlinkat(int directory, const char * name, int flags) noexcept
{
    static auto real = (int (*)(int, const char *, int)) dlsym(RTLD_NEXT, "unlinkat");
    if (pausing && is_collector && std::string_view(name).starts_with("tmp-")) {
        is_collector = false;
        checked.set_value();
        returned.get_future().wait();
    }
    return real(directory, name, flags);
}

int main(int, char ** arguments)
{
    std::string mode = arguments[1];
    std::filesystem::path root = arguments[2];
    initLibStore(false);
    auto store = openStore("local?root=" + root.string()).dynamic_pointer_cast<LocalStore>();
    auto store_directory = root / "nix/store";
    if (mode == "descriptors") {
        while (dup(1) >= 0) {}
        auto stop = std::chrono::steady_clock::now() + std::chrono::seconds(2);
        unix::interruptCheck = [&] { return std::chrono::steady_clock::now() > stop; };
        try {
            store->createTempDirInStore();
            std::cout << "returned\n";
        } catch (BaseError & error) {
            std::cout << "after 2 s: " << error.what() << "\n";
        }
        unix::interruptCheck = nullptr;
        closefrom(4);
        size_t count = 0;
        for (auto & entry : std::filesystem::directory_iterator(store_directory))
            count += entry.path().filename().string().starts_with("tmp-");
        std::cout << "temporary directories left in the store: " << count << std::endl;
        _exit(0);
    }
    pausing = true;
    std::thread creator([&] {
        is_creator = true;
        auto [directory, descriptor] = store->createTempDirInStore();
        std::cout << "creator: locked and exists: " << pathExists(directory) << std::endl;
        returned.set_value();
        std::this_thread::sleep_for(std::chrono::seconds(1));
        std::cout << "creator: still holds the lock, exists: " << pathExists(directory) << std::endl;
    });
    created.get_future().wait();
    std::thread collector([&] {
        is_collector = true;
        GCOptions options;
        GCResults results;
        options.action = GCOptions::gcDeleteDead;
        store->collectGarbage(options, results);
    });
    creator.join();
    collector.join();
}
