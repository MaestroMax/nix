//VC: two threads in LocalStore::addTempRoots; one guard's destructor releases the lock that both rely on
//VC: injected: pauses in two writes, to order the threads; the collector's pause uses nix's own test hook _NIX_TEST_GC_SYNC_2
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include <dlfcn.h>
#include <fcntl.h>
#include <future>
#include <iostream>
#include <sys/file.h>
#include <sys/stat.h>
#include <thread>
using namespace nix;

enum Role { bystander, first, second };
static thread_local Role role = bystander;
static bool with_first_thread;
static std::promise<void> first_has_guard, second_has_guard, second_is_writing, resume;

extern "C" int flock(int descriptor, int operation) noexcept
{
    static auto real = (int (*)(int, int)) dlsym(RTLD_NEXT, "flock");
    int result = real(descriptor, operation);
    if (role == second && operation == (LOCK_SH | LOCK_NB))
        second_has_guard.set_value();
    if (role == first && operation == (LOCK_SH | LOCK_NB)) {
        //VC: long enough for the second thread to pass createTempRootsFile
        first_has_guard.set_value();
        std::this_thread::sleep_for(std::chrono::milliseconds(300));
    }
    return result;
}

extern "C" ssize_t write(int descriptor, const void * bytes, size_t size)
{
    static auto real = (ssize_t (*)(int, const void *, size_t)) dlsym(RTLD_NEXT, "write");
    if (role != bystander && size > 0 && ((const char *) bytes)[size - 1] == 0) {
        if (role == first) {
            second_has_guard.get_future().wait();
        } else {
            second_is_writing.set_value();
            resume.get_future().wait();
        }
        role = bystander;
    }
    return real(descriptor, bytes, size);
}

int main(int, char ** arguments)
{
    with_first_thread = std::string(arguments[1]) == "two";
    std::string root = arguments[2], nix = arguments[4], fifo = root + "/fifo";
    initLibStore(false);
    auto store = openStore("local?root=" + root).dynamic_pointer_cast<LocalStore>();
    auto path = store->parseStorePath(arguments[3]);
    auto other = store->parseStorePath("/nix/store/00000000000000000000000000000000-other");
    store->addTempRoot(other);
    mkfifo(fifo.c_str(), 0600);

    std::thread earlier([&] {
        if (!with_first_thread)
            return;
        role = first;
        store->addTempRoot(other);
    });
    if (with_first_thread)
        first_has_guard.get_future().wait();
    std::thread protector([&] {
        role = second;
        store->addTempRoot(path);
        std::cout << "addTempRoot returned, path is valid: " << store->isValidPathUncached(path) << std::endl;
    });
    earlier.join();
    second_is_writing.get_future().wait();
    std::thread collector([&] {
        auto command = "_NIX_TEST_GC_SYNC_2=" + fifo + " " + nix + " store gc --extra-experimental-features nix-command --store 'local?root=" + root + "' 2>&1";
        system(command.c_str());
    });
    std::this_thread::sleep_for(std::chrono::seconds(2));
    resume.set_value();
    protector.join();
    close(open(fifo.c_str(), O_WRONLY));
    collector.join();
    std::cout << "after the collector finished, process still running, path is valid: " << store->isValidPathUncached(path) << std::endl;
}
