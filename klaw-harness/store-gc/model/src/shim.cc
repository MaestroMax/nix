#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-settings.hh"
#include "nix/store/local-store.hh"
#include "nix/store/sqlite.hh"
#include "nix/store/store-open.hh"
#include "nix/util/archive.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include "nix/util/serialise.hh"
#include "nix/util/signals.hh"
#include "nix/util/signals-impl.hh"
#include <atomic>
#include <functional>
#include <memory>
#include <optional>
#include <sys/syscall.h>
#include <thread>
#include <unistd.h>

using namespace nix;

//VC: each simulated process has its own process id, because the temporary roots file is named after it
static std::atomic<pid_t> simulated_process_id{0};

extern "C" pid_t getpid()
{
    auto simulated = simulated_process_id.load();
    return simulated ? simulated : (pid_t) syscall(SYS_getpid);
}

//VC: gives the model a deterministic hook at every message the collector prints
struct ObservingLogger : Logger
{
    std::function<void(std::string_view)> observe;
    std::string all;

    void log(Verbosity, std::string_view message) noexcept override
    {
        all += std::string(message) + "\n";
        if (observe)
            observe(message);
    }
    void logEI(const ErrorInfo & info) noexcept override
    {
        all += info.msg.str() + "\n";
    }
};

static ObservingLogger observing_logger;
static constexpr int path_count = 3;
static constexpr int short_lived = 2;
static const char * const path_names[path_count] = {"leaf", "middle", "top"};
static std::string path_archives[path_count];
static std::vector<StorePath> store_paths;
static std::filesystem::path template_directory;

//VC: remove terminal colour codes, which nix puts around quoted values
static std::string plain(std::string_view text)
{
    std::string out;
    for (size_t i = 0; i < text.size(); ++i) {
        if (text[i] == '\e') {
            while (i < text.size() && text[i] != 'm')
                ++i;
            continue;
        }
        out += text[i];
    }
    return out;
}

static std::shared_ptr<LocalStore> open_process(const std::filesystem::path & directory, pid_t process_id)
{
    simulated_process_id = process_id;
    std::shared_ptr<Store> store = openStore("local?root=" + directory.string());
    auto local = std::dynamic_pointer_cast<LocalStore>(store);
    simulated_process_id = 0;
    return local;
}

//VC: a path refers to the path before it: top -> middle -> leaf
static StorePath add_path(LocalStore & store, int path)
{
    StringSource source{path_archives[path]};
    StorePathSet references;
    if (path > 0)
        references.insert(store_paths[path - 1]);
    return store.addToStoreFromDump(
        source,
        path_names[path],
        FileSerialisationMethod::NixArchive,
        ContentAddressMethod::Raw::NixArchive,
        HashAlgorithm::SHA256,
        references,
        NoRepair);
}

void nix_init()
{
    initLibStore(false);
    auto & local_settings = settings.getLocalSettings();
    local_settings.buildUsersGroup = "";
    local_settings.getGCSettings().reservedSize = 0;
    logger = &observing_logger;
    template_directory = createTempDir("/dev/shm", "nixklaw-template");
    //VC: paths must be computed in order, because each contains the store path of the one before it
    auto scratch = open_process(template_directory / "scratch", 0);
    for (int path = 0; path < path_count; ++path) {
        auto content = template_directory / path_names[path];
        createDirs(content / "inner");
        auto text = path ? scratch->printStorePath(store_paths[path - 1]) : std::string("nothing");
        writeFile(content / "one", text);
        writeFile(content / "inner" / "two", text + path_names[path]);
        StringSink sink;
        dumpPath(content, sink);
        path_archives[path] = sink.s;
        store_paths.push_back(add_path(*scratch, path));
    }
    scratch.reset();
    open_process(template_directory / "empty", 0).reset();
}

struct World
{
    std::filesystem::path directory = createTempDir("/dev/shm", "nixklaw");
    std::filesystem::path state = directory / "nix/var/nix";
    std::filesystem::path real_store = directory / "nix/store";
    std::filesystem::path user_links = directory / "home";
    AutoDelete cleanup{directory, true};
    bool shared_process;
    std::shared_ptr<LocalStore> processes[3];

    World(bool shared_process)
        : shared_process(shared_process)
    {
        std::filesystem::copy(template_directory / "empty", directory, std::filesystem::copy_options::recursive);
        createDirs(user_links);
    }

    pid_t process_id(int party)
    {
        return shared_process ? 5000 : 5000 + party;
    }

    LocalStore & process(int party)
    {
        if (!processes[party])
            processes[party] = open_process(directory, process_id(party));
        return *processes[party];
    }

    //VC: a killed process loses its locks but leaves its temporary roots file behind
    void crash(int party)
    {
        auto file = state / "temproots" / std::to_string(process_id(party));
        auto saved = directory / "saved";
        bool existed = pathExists(file);
        if (existed)
            std::filesystem::rename(file, saved);
        processes[party].reset();
        if (existed)
            std::filesystem::rename(saved, file);
    }

    std::filesystem::path user_link(int path)
    {
        return user_links / path_names[path];
    }

    void act(uint8_t action, int party, int path)
    {
        auto & store = process(party);
        switch (action) {
        case 0:
            add_path(store, path);
            break;
        case 1:
            store.addTempRoot(store_paths[path]);
            break;
        case 2:
            store.addPermRoot(store_paths[path], user_link(path));
            break;
        case 4:
            add_path(store, path);
            store.addPermRoot(store_paths[path], user_link(path));
            break;
        case 3:
            try {
                store.queryPathInfo(store_paths[path]);
            } catch (InvalidPath &) {
            }
            break;
        }
    }

    void observe(StepResult & result)
    {
        SQLite database(state / "db/db.sqlite", {.mode = SQLiteOpenMode::NoCreate, .useWAL = true});
        SQLiteStmt query(database, "select hash from ValidPaths where path = ?;");
        for (int path = 0; path < path_count; ++path) {
            auto real_path = real_store / store_paths[path].to_string();
            if (pathExists(real_path))
                result.on_disk |= 1 << path;
            auto use(query.use().apply("/nix/store/" + store_paths[path].to_string()));
            if (!use.next())
                continue;
            result.valid |= 1 << path;
            HashSink sink{HashAlgorithm::SHA256};
            if (pathExists(real_path))
                dumpPath(real_path, sink);
            if (sink.finish().hash.to_string(HashFormat::Base16, true) != use.getStr(0))
                result.damaged |= 1 << path;
        }
        SQLiteStmt dangling(database, "select count(*) from Refs where reference not in (select id from ValidPaths) or referrer not in (select id from ValidPaths);");
        auto use(dangling.use());
        use.next();
        result.dangling = use.getInt(0) != 0;
        for (auto & entry : std::filesystem::directory_iterator(real_store)) {
            auto name = entry.path().filename().string();
            bool known = name == ".links";
            for (auto & path : store_paths)
                known |= name == path.to_string();
            result.unknown_entries += !known;
        }
    }

    void collect(const StoreEvent & event, StepResult & result)
    {
        auto & collector = process(event.party);
        if (event.stage)
            process(event.action_party);
        std::optional<std::thread> blocked_client;
        std::atomic<bool> client_done{false};
        int deletions = 0;
        auto start_action = [&](std::optional<int> being_deleted) {
            result.action_ran = true;
            result.deleted_before_action = result.deleted;
            auto action = [&, event]() {
                try {
                    act(event.action, event.action_party, event.path);
                } catch (std::exception & error) {
                    result.action_failed = true;
                    result.message = plain(error.what());
                }
            };
            //VC: the client of a path that is being deleted has to wait, so it needs its own thread
            if (being_deleted == event.path) {
                blocked_client.emplace([&, action]() {
                    action();
                    client_done = true;
                });
                //VC: deletion is paused here, so a client that finishes now was acknowledged too early
                std::this_thread::sleep_for(std::chrono::milliseconds(10));
                result.acknowledged_early = client_done;
            } else
                action();
        };
        bool acting = false;
        observing_logger.observe = [&](std::string_view coloured) {
            if (acting || simulated_process_id)
                return;
            auto message = plain(coloured);
            std::optional<int> being_deleted;
            if (message.starts_with("deleting '/nix/store/")) {
                ++deletions;
                for (int path = 0; path < path_count; ++path)
                    if (message == "deleting '/nix/store/" + std::string(store_paths[path].to_string()) + "'") {
                        being_deleted = path;
                        result.deleted |= 1 << path;
                    }
            }
            bool now = event.stage == 1   ? message.starts_with("finding garbage collector roots")
                       : event.stage == 2 ? message.starts_with("removing stale link from")
                       : event.stage == 3 ? message.starts_with("removing stale temporary roots file")
                       : event.stage == 4 ? message == "deleting garbage..."
                       : event.stage >= 5 ? being_deleted && deletions == event.stage - 4
                                          : false;
            if (!now || result.action_ran)
                return;
            acting = true;
            start_action(being_deleted);
            acting = false;
        };
        observing_logger.all.clear();
        uint32_t checks = 0;
        if (event.interrupt_after)
            unix::interruptCheck = [&]() { return ++checks >= event.interrupt_after; };
        GCOptions options;
        if (event.limited)
            options.maxFreed = 1;
        GCResults results;
        try {
            collector.collectGarbage(options, results);
        } catch (Interrupted &) {
            result.interrupted = true;
        } catch (std::exception & error) {
            result.failed = true;
            result.message = plain(error.what());
        }
        unix::interruptCheck = nullptr;
        observing_logger.observe = nullptr;
        if (blocked_client)
            blocked_client->join();
        result.reported_bug = observing_logger.all.find("BUG:") != std::string::npos;
    }

    void run(const StoreEvent & event, StepResult & result)
    {
        switch (event.kind) {
        case 0:
            act(event.action, event.party, event.path);
            break;
        case 1:
            if (pathExists(user_link(event.path)))
                std::filesystem::remove(user_link(event.path));
            break;
        case 2:
            processes[event.party].reset();
            break;
        case 3:
            crash(event.party);
            break;
        case 4:
            collect(event, result);
            break;
        }
        processes[short_lived].reset();
    }
};

//VC: 0: empty store, 1: leaf valid, 2: all valid, 3: all valid and one stale indirect root for leaf,
//VC: 4: all valid and party 0 crashed leaving a temporary roots file,
//VC: 5: all valid and the directory lists leaf first, so one search queues all three paths for deletion
static void prepare(World & world, uint8_t seed)
{
    int count = seed == 0 ? 0 : seed == 1 ? 1 : path_count;
    for (int path = 0; path < count; ++path)
        add_path(world.process(short_lived), path);
    if (seed == 3) {
        world.process(short_lived).addPermRoot(store_paths[0], world.user_link(0));
        std::filesystem::remove(world.user_link(0));
    }
    world.processes[short_lived].reset();
    if (seed == 5)
        for (int path = path_count - 1; path >= 0; --path) {
            //VC: tmpfs lists the newest entry first
            auto real_path = world.real_store / store_paths[path].to_string();
            std::filesystem::rename(real_path, world.directory / "moved");
            std::filesystem::rename(world.directory / "moved", real_path);
        }
    if (seed == 4) {
        world.process(0).addTempRoot(store_paths[2]);
        world.crash(0);
    }
}

rust::Vec<StepResult> replay_store(uint8_t seed, bool shared_process, rust::Slice<const StoreEvent> events)
{
    World world(shared_process);
    prepare(world, seed);
    rust::Vec<StepResult> out;
    for (auto & event : events) {
        StepResult result{};
        try {
            world.run(event, result);
        } catch (std::exception & error) {
            result.failed = true;
            result.message = plain(error.what());
        }
        world.observe(result);
        out.push_back(std::move(result));
    }
    return out;
}

uint32_t interruption_points(uint8_t seed)
{
    World world(false);
    prepare(world, seed);
    auto & collector = world.process(short_lived);
    uint32_t checks = 0;
    unix::interruptCheck = [&]() {
        ++checks;
        return false;
    };
    GCOptions options;
    GCResults results;
    collector.collectGarbage(options, results);
    unix::interruptCheck = nullptr;
    return checks;
}
