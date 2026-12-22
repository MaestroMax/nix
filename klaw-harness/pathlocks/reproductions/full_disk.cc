//VC: no injection: on a full disk, two processes end up holding the same path lock
#include "nix/store/globals.hh"
#include "nix/store/pathlocks.hh"
#include <chrono>
#include <iostream>
#include <memory>
#include <sys/wait.h>
#include <thread>
#include <unistd.h>
using namespace nix;

//VC: print with the time since start, in tenths of a second
static auto start = std::chrono::steady_clock::now();
void say(const std::string & text)
{
    auto tenths = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - start).count() / 100;
    std::cout << tenths / 10 << "." << tenths % 10 << " s  " << text << std::endl;
}
void sleep_until_tenths(int tenths) { std::this_thread::sleep_until(start + std::chrono::milliseconds(tenths * 100)); }

int main(int, char ** arguments)
{
    std::filesystem::path path = std::filesystem::path(arguments[1]) / "output";
    initLibStore(false);
    if (fork() == 0) {
        auto locks = std::make_unique<PathLocks>(std::set{path});
        locks->setDeletion(true);
        say("first: holds the lock");
        sleep_until_tenths(10);
        locks.reset();
        say("first: released the lock, process still running");
        sleep_until_tenths(30);
        say("first: exits");
        _exit(0);
    }
    if (fork() == 0) {
        sleep_until_tenths(5);
        say("second: waits for the lock");
        PathLocks locks({path});
        say("second: HOLDS the lock");
        sleep_until_tenths(50);
        say("second: done");
        _exit(0);
    }
    if (fork() == 0) {
        sleep_until_tenths(20);
        PathLocks locks;
        say(std::string("third: attempt without waiting: ") + (locks.lockPaths({path}, "", false) ? "HOLDS the lock" : "refused"));
        sleep_until_tenths(50);
        say("third: done");
        _exit(0);
    }
    while (wait(nullptr) > 0) {}
}
