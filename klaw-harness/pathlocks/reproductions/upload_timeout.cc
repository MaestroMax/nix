//VC: the lines of build-remote.cc around the upload lock, with 1 second instead of 15 minutes
#include "nix/store/globals.hh"
#include "nix/store/pathlocks.hh"
#include <chrono>
#include <iostream>
#include <signal.h>
#include <thread>
#include <unistd.h>
using namespace nix;
static void handleAlarm(int) { (void) !write(1, "alarm handler ran\n", 18); }

int main(int, char ** arguments)
{
    std::string file = std::string(arguments[1]) + "/upload-lock";
    initLibStore(false);
    auto other = openLockFile(file, true), uploadLock = openLockFile(file, true);
    lockFile(other.get(), ltWrite, true);
    std::thread([&] { std::this_thread::sleep_for(std::chrono::seconds(4)); lockFile(other.get(), ltNone, false); }).detach();
    auto start = std::chrono::steady_clock::now();
    auto old = signal(SIGALRM, handleAlarm);
    alarm(1);
    bool locked = lockFile(uploadLock.get(), ltWrite, true);
    alarm(0);
    struct sigaction action;
    sigaction(SIGALRM, nullptr, &action);
    signal(SIGALRM, old);
    std::cout << "lockFile returned " << locked << " after "
              << std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count()
              << " s; other holder released at 4 s; SA_RESTART set: " << bool(action.sa_flags & SA_RESTART) << "\n";
}
