//VC: races around the collector that need an exact order; each one prints what the client was told and what is left
//VC: every simulated process has its own LocalStore and process id; the collector's messages are the points of interleaving
#include "nix/store/gc-store.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-settings.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/store/store-cast.hh"
#include "nix/util/archive.hh"
#include "nix/util/environment-variables.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include "nix/util/signals.hh"
#include "nix/util/terminal.hh"
#include "nix/util/signals-impl.hh"
#include <dlfcn.h>
#include <future>
#include <iostream>
#include <sys/syscall.h>
#include <thread>
using namespace nix;

static std::atomic<pid_t> simulated_process_id{0};
extern "C" pid_t getpid()
{
    auto simulated = simulated_process_id.load();
    return simulated ? simulated : (pid_t) syscall(SYS_getpid);
}

static thread_local std::function<void()> before_recording_root;
extern "C" ssize_t write(int descriptor, const void * data, size_t size)
{
    static auto real = (ssize_t (*)(int, const void *, size_t)) dlsym(RTLD_NEXT, "write");
    //VC: only a record in the temporary roots file is a store path that ends with a zero byte
    if (before_recording_root && size && ((const char *) data)[0] == '/' && ((const char *) data)[size - 1] == 0)
        std::exchange(before_recording_root, nullptr)();
    return real(descriptor, data, size);
}

static std::function<void()> before_link_rename;
extern "C" int rename(const char * from, const char * to) noexcept
{
    static auto real = (int (*)(const char *, const char *)) dlsym(RTLD_NEXT, "rename");
    if (before_link_rename && std::string_view(from).find("/.tmp-link") != std::string_view::npos)
        std::exchange(before_link_rename, nullptr)();
    return real(from, to);
}

struct ObservingLogger : Logger
{
    std::function<void(const std::string &)> observe;
    void log(Verbosity, std::string_view message) noexcept override
    {
        auto text = filterANSIEscapes(message, true);
        if (observe)
            observe(text);
    }
    void logEI(const ErrorInfo &) noexcept override {}
} observing_logger;

static std::shared_ptr<LocalStore> process(pid_t process_id)
{
    simulated_process_id = process_id;
    std::shared_ptr<Store> store = openStore("local");
    simulated_process_id = 0;
    return std::dynamic_pointer_cast<LocalStore>(store);
}

static StorePath add(Store & store, const std::string & name, const std::string & content = "")
{
    StringSource source{std::string_view(content.empty() ? name : content)};
    return store.addToStoreFromDump(source, name, FileSerialisationMethod::Flat, ContentAddressMethod::Raw::Flat, HashAlgorithm::SHA256, {}, NoRepair);
}

static void collect(LocalStore & store, std::function<void(const std::string &)> observe)
{
    observing_logger.observe = observe;
    GCResults results;
    store.collectGarbage(GCOptions{}, results);
    observing_logger.observe = nullptr;
}

static void show(const std::string & when, const StorePath & path)
{
    auto store = process(9999);
    std::cout << when << ": valid=" << store->isValidPath(path) << " on disk=" << pathExists(store->toRealPath(path)) << "\n";
}

//VC: the root is recorded in the file only after the collector's acknowledgement, so the next collection can miss it
static void acknowledged_then_recorded()
{
    auto client = process(1), first = process(2), second = process(3);
    auto path = add(*process(4), "path");
    std::promise<void> paused, resume, returned;
    std::thread client_thread;
    collect(*first, [&](const std::string & message) {
        if (!message.starts_with("finding garbage collector roots"))
            return;
        client_thread = std::thread([&]() {
            before_recording_root = [&]() {
                paused.set_value();
                resume.get_future().wait();
            };
            client->addTempRoot(path);
            returned.set_value();
        });
        paused.get_future().wait();
    });
    std::cout << "first collection finished; the client has its acknowledgement\n";
    collect(*second, [&](const std::string & message) {
        if (message != "deleting garbage...")
            return;
        resume.set_value();
        returned.get_future().wait();
        show("second collection before deleting; addTempRoot has returned", path);
    });
    client_thread.join();
    show("after the second collection, client still running", path);
}

//VC: an interrupted client leaves an unread acknowledgement, which then answers its next request
static void interrupted_acknowledgement()
{
    struct sigaction action{};
    action.sa_handler = [](int) {};
    sigaction(SIGUSR1, &action, nullptr);
    auto client = process(1), collector = process(2);
    std::vector<StorePath> paths;
    for (auto name : {"one", "two"})
        paths.push_back(add(*process(4), name));
    int deletions = 0;
    std::optional<StorePath> second;
    collect(*collector, [&](const std::string & message) {
        if (!message.starts_with("deleting '"))
            return;
        size_t index = message.find(paths[0].to_string()) != std::string::npos ? 0 : 1;
        if (++deletions == 1) {
            second = paths[1 - index];
            std::atomic<bool> interrupted{false};
            std::thread client_thread([&]() {
                unix::interruptCheck = [&]() { return interrupted.load(); };
                try {
                    client->addTempRoot(paths[index]);
                } catch (Interrupted &) {
                    std::cout << "client: interrupted while waiting, as with Ctrl-C in nix repl\n";
                }
                unix::interruptCheck = nullptr;
            });
            std::this_thread::sleep_for(std::chrono::milliseconds(200));
            interrupted = true;
            pthread_kill(client_thread.native_handle(), SIGUSR1);
            client_thread.join();
        } else if (deletions == 2) {
            auto done = std::async(std::launch::async, [&]() { add(*client, std::string(second->name())); });
            bool early = done.wait_for(std::chrono::seconds(2)) == std::future_status::ready;
            std::cout << "client: added the path that is being deleted, and returned "
                      << (early ? "before" : "after") << " the deletion was finished\n";
            if (!early)
                //VC: correct behaviour: the client stays blocked, and the future's destructor would wait for ever here
                std::_Exit(0);
        }
    });
    show("after the collection, client still running", *second);
}

//VC: the collector removes the temporary link that optimisePath is about to rename
static void temporary_link()
{
    settings.getLocalSettings().autoOptimiseStore = true;
    auto client = process(1), collector = process(2);
    add(*client, "original", "same content");
    before_link_rename = [&]() { collect(*collector, nullptr); };
    try {
        add(*client, "copy", "same content");
        std::cout << "client: added\n";
    } catch (Error & error) {
        std::cout << "client: add failed: " << filterANSIEscapes(error.what(), true) << "\n";
    }
}

//VC: a process looks up a missing path; somebody else builds and roots it; the process collects
//VC: nix-daemon turns the path info cache off, so only processes that open the store directly are affected
static void cached_lookup(const std::string & store_uri)
{
    auto store = store_uri == "local" ? ref<Store>(process(2)) : openStore(store_uri);
    auto builder = process(1);
    auto path = builder->makeFixedOutputPathFromCA("path", TextInfo{.hash = hashString(HashAlgorithm::SHA256, "path"), .references = {}});
    try {
        store->queryPathInfo(path);
    } catch (InvalidPath &) {
        std::cout << "process: looked the path up, and it is missing\n";
    }
    StringSource source{std::string_view("path")};
    builder->addToStoreFromDump(source, "path", FileSerialisationMethod::Flat, ContentAddressMethod::Raw::Text, HashAlgorithm::SHA256, {}, NoRepair);
    builder->addPermRoot(path, std::filesystem::path(getEnv("HOME").value()) / "result");
    builder.reset();
    show("another process built the path and registered ./result as its root", path);
    GCResults results;
    require<GcStore>(*store).collectGarbage(GCOptions{}, results);
    show("after the first process's collection", path);
}

int main(int count, char ** arguments)
{
    initLibStore(false);
    settings.getLocalSettings().buildUsersGroup = "";
    logger = &observing_logger;
    std::string name = count > 1 ? arguments[1] : "";
    if (name == "acknowledged-then-recorded")
        acknowledged_then_recorded();
    else if (name == "interrupted-acknowledgement")
        interrupted_acknowledgement();
    else if (name == "temporary-link")
        temporary_link();
    else if (name == "cached-lookup")
        cached_lookup(count > 2 ? "unix://" + getEnv("NIX_DAEMON_SOCKET_PATH").value() : "local");
    else
        return 1;
}
