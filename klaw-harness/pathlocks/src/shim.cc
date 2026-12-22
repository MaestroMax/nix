#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/globals.hh"
#include "nix/store/pathlocks.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include "nix/util/signals.hh"
#include <algorithm>
#include <array>
#include <cstdarg>
#include <cstring>
#include <cxxabi.h>
#include <deque>
#include <dlfcn.h>
#include <fcntl.h>
#include <map>
#include <memory>
#include <optional>
#include <sys/file.h>
#include <sys/stat.h>
#include <ucontext.h>
#include <unistd.h>
#include <vector>

using namespace nix;

namespace {

constexpr int party_limit = 3;
constexpr size_t stack_size = 256 * 1024;

struct TrackedDescriptor
{
    int party;
    int path;
    ino_t inode;
    bool open = true;
    bool locked = false;
    bool closed_while_releasing = false;
};

struct Fiber
{
    ucontext_t context;
    //VC: the C++ runtime keeps exception state per thread, so each fiber needs its own copy
    std::array<unsigned char, 16> exception_state{};
    PartyProgram program;
    Phase phase = Phase::NotStarted;
    Operation waiting = Operation::Nothing;
    int subject = -1;
    int descriptor = -1;
    bool interrupted = false;
    bool threw = false;
    Fault fault = Fault::None;
};

struct World
{
    std::string directory;
    std::vector<Fiber> fibers;
    //VC: in opening order, newest looked up first because numbers repeat; a deque, because paused parties keep pointers into it
    std::deque<std::pair<int, TrackedDescriptor>> descriptors;
    std::vector<SystemCall> calls;
    ucontext_t scheduler;
    std::array<unsigned char, 16> scheduler_exception_state{};
    int current = -1;
};

World * world = nullptr;
std::array<std::unique_ptr<char[]>, party_limit> stacks;

template<typename Function>
Function next_definition(const char * name)
{
    return reinterpret_cast<Function>(dlsym(RTLD_NEXT, name));
}

int real_open(const char * path, int flags, mode_t mode)
{
    static auto function = next_definition<int (*)(const char *, int, ...)>("open64");
    return function(path, flags, mode);
}

int real_flock(int descriptor, int operation)
{
    static auto function = next_definition<int (*)(int, int)>("flock");
    return function(descriptor, operation);
}

int real_fstat(int descriptor, struct stat * status)
{
    static auto function = next_definition<int (*)(int, struct stat *)>("fstat64");
    return function(descriptor, status);
}

int real_unlink(const char * path)
{
    static auto function = next_definition<int (*)(const char *)>("unlink");
    return function(path);
}

ssize_t real_write(int descriptor, const void * bytes, size_t size)
{
    static auto function = next_definition<ssize_t (*)(int, const void *, size_t)>("write");
    return function(descriptor, bytes, size);
}

int real_close(int descriptor)
{
    static auto function = next_definition<int (*)(int)>("close");
    return function(descriptor);
}

void swap_exception_state(std::array<unsigned char, 16> & save, std::array<unsigned char, 16> & load)
{
    auto * live = reinterpret_cast<unsigned char *>(abi::__cxa_get_globals());
    std::memcpy(save.data(), live, save.size());
    std::memcpy(live, load.data(), load.size());
}

//VC: suspend the running party just before a system call; returns the fault to inject, if any
Fault pause_before(Operation operation, int path, int descriptor)
{
    auto & fiber = world->fibers[world->current];
    fiber.waiting = operation;
    fiber.subject = path;
    fiber.descriptor = descriptor;
    swap_exception_state(fiber.exception_state, world->scheduler_exception_state);
    swapcontext(&fiber.context, &world->scheduler);
    auto fault = fiber.fault;
    fiber.fault = Fault::None;
    fiber.waiting = Operation::Nothing;
    return fault;
}

bool in_party()
{
    return world && world->current >= 0;
}

//VC: index of a lock file inside the replay directory, or -1 for every other file
int tracked_path(const char * path)
{
    if (!in_party())
        return -1;
    std::string_view text(path);
    if (text.starts_with(world->directory) && text.ends_with(".lock"))
        return text[text.size() - 6] - '0';
    return -1;
}

TrackedDescriptor * tracked_descriptor(int descriptor)
{
    if (in_party())
        for (auto entry = world->descriptors.rbegin(); entry != world->descriptors.rend(); ++entry)
            if (entry->first == descriptor)
                return &entry->second;
    return nullptr;
}

ino_t inode_at(int path)
{
    struct stat status;
    auto name = world->directory + "/p" + std::to_string(path) + ".lock";
    return lstat(name.c_str(), &status) == 0 ? status.st_ino : 0;
}

void record(Operation operation, int path, int result, bool on_live_file, bool foreign, bool closed_descriptor)
{
    world->calls.push_back({
        (uint8_t) world->current, operation, (uint8_t) path, result, on_live_file, foreign, closed_descriptor});
}

} // namespace

//VC: the executable's definitions win over libc's for the nix libraries too
extern "C" int open64(const char * path, int flags, ...)
{
    va_list arguments;
    va_start(arguments, flags);
    mode_t mode = flags & O_CREAT ? va_arg(arguments, mode_t) : 0;
    va_end(arguments);
    int index = tracked_path(path);
    if (index < 0)
        return real_open(path, flags, mode);
    if (pause_before(Operation::Open, index, -1) == Fault::SystemCallFails) {
        record(Operation::Open, index, -1, false, false, false);
        errno = EMFILE;
        return -1;
    }
    int descriptor = real_open(path, flags, mode);
    struct stat status{};
    real_fstat(descriptor, &status);
    world->descriptors.push_back({descriptor, {world->current, index, status.st_ino}});
    record(Operation::Open, index, 0, true, false, false);
    return descriptor;
}

extern "C" int flock(int descriptor, int operation) noexcept
{
    auto * tracked = tracked_descriptor(descriptor);
    if (!tracked)
        return real_flock(descriptor, operation);
    bool wait = !(operation & LOCK_NB);
    auto kind = wait ? Operation::LockWaiting : Operation::LockTrying;
    if (pause_before(kind, tracked->path, descriptor) == Fault::SignalWithoutInterrupt) {
        record(kind, tracked->path, -1, false, false, false);
        errno = EINTR;
        return -1;
    }
    //VC: the scheduler only resumes a waiting flock when it can succeed, so it never blocks for real
    int result = real_flock(descriptor, operation | LOCK_NB);
    int error = errno;
    if (result == 0)
        tracked->locked = true;
    record(kind, tracked->path, result, inode_at(tracked->path) == tracked->inode, false, !tracked->open);
    errno = error;
    return result;
}

extern "C" int fstat64(int descriptor, struct stat64 * status) noexcept
{
    auto * tracked = tracked_descriptor(descriptor);
    if (!tracked)
        return real_fstat(descriptor, reinterpret_cast<struct stat *>(status));
    pause_before(Operation::Status, tracked->path, descriptor);
    int result = real_fstat(descriptor, reinterpret_cast<struct stat *>(status));
    record(Operation::Status, tracked->path, status->st_size != 0, inode_at(tracked->path) == tracked->inode, false, false);
    return result;
}

extern "C" int unlink(const char * path) noexcept
{
    int index = tracked_path(path);
    if (index < 0)
        return real_unlink(path);
    if (pause_before(Operation::Unlink, index, -1) == Fault::SystemCallFails) {
        record(Operation::Unlink, index, -1, true, false, false);
        errno = EACCES;
        return -1;
    }
    bool foreign = false;
    auto inode = inode_at(index);
    for (auto & [_, other] : world->descriptors)
        foreign |= inode && other.open && other.locked && other.inode == inode && other.party != world->current;
    int result = real_unlink(path);
    int error = errno;
    record(Operation::Unlink, index, result, inode != 0, foreign, false);
    errno = error;
    return result;
}

extern "C" ssize_t write(int descriptor, const void * bytes, size_t size)
{
    auto * tracked = tracked_descriptor(descriptor);
    if (!tracked)
        return real_write(descriptor, bytes, size);
    if (pause_before(Operation::Write, tracked->path, descriptor) == Fault::SystemCallFails) {
        record(Operation::Write, tracked->path, -1, false, false, !tracked->open);
        errno = ENOSPC;
        return -1;
    }
    if (!tracked->open) {
        record(Operation::Write, tracked->path, -1, false, false, true);
        errno = EBADF;
        return -1;
    }
    auto result = real_write(descriptor, bytes, size);
    record(Operation::Write, tracked->path, 0, false, false, false);
    return result;
}

extern "C" int close(int descriptor)
{
    auto * tracked = tracked_descriptor(descriptor);
    if (!tracked)
        return real_close(descriptor);
    pause_before(Operation::Close, tracked->path, descriptor);
    if (!tracked->open) {
        record(Operation::Close, tracked->path, -1, false, false, true);
        errno = EBADF;
        return -1;
    }
    tracked->open = false;
    tracked->locked = false;
    tracked->closed_while_releasing = world->fibers[world->current].phase == Phase::Releasing;
    record(Operation::Close, tracked->path, 0, false, false, false);
    return real_close(descriptor);
}

namespace {

struct SilentLogger : Logger
{
    void log(Verbosity, std::string_view) noexcept override {}
    void logEI(const ErrorInfo &) noexcept override {}
};

std::set<std::filesystem::path> lockable_paths(uint8_t mask)
{
    std::set<std::filesystem::path> paths;
    for (int index = 0; index < 2; ++index)
        if (mask & (1 << index))
            paths.insert(std::filesystem::path(world->directory) / ("p" + std::to_string(index)));
    return paths;
}

//VC: what one party does: lock, hold, release; like the callers in local-store.cc and derivation-building-goal.cc
void party_body(Fiber & fiber)
{
    auto paths = lockable_paths(fiber.program.paths);
    try {
        std::optional<PathLocks> locks;
        fiber.phase = Phase::Locking;
        if (fiber.program.lock_in_constructor)
            locks.emplace(paths);
        else {
            locks.emplace();
            if (!locks->lockPaths(paths, "", fiber.program.wait)) {
                fiber.phase = Phase::Refused;
                pause_before(Operation::Nothing, -1, -1);
                fiber.phase = Phase::Releasing;
                locks.reset();
                fiber.phase = Phase::Finished;
                return;
            }
        }
        fiber.phase = Phase::Holding;
        pause_before(Operation::Nothing, -1, -1);
        locks->setDeletion(fiber.program.delete_files);
        fiber.phase = Phase::Releasing;
        if (fiber.program.unlock_explicitly)
            locks->unlock();
        locks.reset();
    } catch (BaseError &) {
        fiber.threw = true;
    } catch (std::exception &) {
        fiber.threw = true;
    }
    fiber.phase = Phase::Finished;
}

void fiber_entry()
{
    auto & fiber = world->fibers[world->current];
    party_body(fiber);
    pause_before(Operation::Nothing, -1, -1);
    abort();
}

void resume(int party)
{
    auto & fiber = world->fibers[party];
    if (fiber.phase == Phase::NotStarted) {
        if (!stacks[party])
            stacks[party] = std::make_unique<char[]>(stack_size);
        getcontext(&fiber.context);
        fiber.context.uc_stack = {stacks[party].get(), 0, stack_size};
        fiber.context.uc_link = nullptr;
        makecontext(&fiber.context, fiber_entry, 0);
    }
    world->current = party;
    swap_exception_state(world->scheduler_exception_state, fiber.exception_state);
    swapcontext(&world->scheduler, &fiber.context);
    world->current = -1;
}

//VC: process exit or kill: the kernel closes every descriptor the party still has
void close_everything_of(int party)
{
    for (auto & [descriptor, tracked] : world->descriptors)
        if (tracked.party == party && tracked.open) {
            real_close(descriptor);
            tracked.open = false;
            tracked.locked = false;
        }
}

bool would_block(Fiber & fiber)
{
    if (fiber.waiting != Operation::LockWaiting)
        return false;
    if (real_flock(fiber.descriptor, LOCK_EX | LOCK_NB) == 0) {
        real_flock(fiber.descriptor, LOCK_UN);
        return false;
    }
    return true;
}

//VC: false when the event cannot happen now
bool apply(const ScheduleEvent & event)
{
    auto & fiber = world->fibers[event.party];
    if (fiber.phase == Phase::Gone)
        return false;
    switch (event.action) {
    case Action::Step:
        if (fiber.phase == Phase::Finished) {
            close_everything_of(event.party);
            fiber.phase = Phase::Gone;
            return true;
        }
        if (would_block(fiber))
            return false;
        resume(event.party);
        return true;
    case Action::Interrupt:
        if (fiber.interrupted || fiber.phase == Phase::NotStarted || fiber.phase == Phase::Finished)
            return false;
        fiber.interrupted = true;
        //VC: a real interrupt also signals the thread, which wakes a waiting flock with EINTR
        if (fiber.waiting == Operation::LockWaiting) {
            fiber.fault = Fault::SignalWithoutInterrupt;
            resume(event.party);
        }
        return true;
    case Action::Signal:
        if (fiber.waiting != Operation::LockWaiting)
            return false;
        fiber.fault = Fault::SignalWithoutInterrupt;
        resume(event.party);
        return true;
    case Action::Fail:
        if (fiber.waiting != event.operation || fiber.phase == Phase::NotStarted)
            return false;
        fiber.fault = Fault::SystemCallFails;
        resume(event.party);
        return true;
    case Action::Kill:
        if (fiber.phase == Phase::NotStarted)
            return false;
        close_everything_of(event.party);
        fiber.phase = Phase::Gone;
        return true;
    default:
        abort();
    }
}

struct ReplayDirectory
{
    static std::string fresh()
    {
        static unsigned long counter = 0;
        static std::string parent = createTempDir("/dev/shm", "nixklaw").string();
        auto directory = parent + "/" + std::to_string(counter++);
        mkdir(directory.c_str(), 0700);
        return directory;
    }

    static void remove(const std::string & directory)
    {
        for (int path = 0; path < 2; ++path)
            real_unlink((directory + "/p" + std::to_string(path) + ".lock").c_str());
        rmdir(directory.c_str());
    }
};

} // namespace

void nix_init()
{
    initLibStore(false);
    logger = new SilentLogger;
    unix::interruptCheck = [] { return in_party() && world->fibers[world->current].interrupted; };
}

WorldView replay_schedule(rust::Slice<const PartyProgram> programs, rust::Slice<const ScheduleEvent> schedule)
{
    World replayed;
    replayed.directory = ReplayDirectory::fresh();
    replayed.fibers.resize(programs.size());
    for (size_t party = 0; party < programs.size(); ++party)
        replayed.fibers[party].program = programs[party];
    world = &replayed;

    WorldView view{};
    for (size_t index = 0; index < schedule.size(); ++index) {
        replayed.calls.clear();
        view.last_event_enabled = apply(schedule[index]);
    }

    for (auto & call : replayed.calls)
        view.calls.push_back(call);
    for (int party = 0; party < (int) programs.size(); ++party) {
        auto & fiber = replayed.fibers[party];
        bool gone = fiber.phase == Phase::Gone;
        int unhandled_exceptions = 0;
        if (!gone)
            std::memcpy(&unhandled_exceptions, fiber.exception_state.data() + 8, 4);
        view.parties.push_back({
            fiber.phase,
            gone ? Operation::Nothing : fiber.waiting,
            gone ? -1 : fiber.subject,
            !gone && would_block(fiber),
            !gone && fiber.interrupted,
            !gone && fiber.threw,
            unhandled_exceptions > 0});
    }
    for (int path = 0; path < 2; ++path) {
        auto live = inode_at(path);
        view.path_exists.push_back(live != 0);
        for (auto & [descriptor, tracked] : replayed.descriptors) {
            auto & owner = replayed.fibers[tracked.party];
            if (tracked.path != path || owner.phase == Phase::Gone || !(tracked.open || tracked.closed_while_releasing))
                continue;
            struct stat status{};
            if (tracked.open)
                real_fstat(descriptor, &status);
            view.descriptors.push_back({
                (uint8_t) tracked.party,
                (uint8_t) path,
                tracked.inode,
                tracked.open,
                tracked.locked,
                tracked.open && tracked.inode == live,
                tracked.open && status.st_size != 0,
                owner.waiting != Operation::Nothing && owner.descriptor == descriptor});
        }
        struct stat status{};
        auto name = replayed.directory + "/p" + std::to_string(path) + ".lock";
        view.path_marked.push_back(live != 0 && lstat(name.c_str(), &status) == 0 && status.st_size != 0);
    }

    for (auto & [descriptor, tracked] : replayed.descriptors)
        if (tracked.open)
            real_close(descriptor);
    world = nullptr;
    ReplayDirectory::remove(replayed.directory);
    return view;
}

namespace {

//VC: ask the kernel, through an unrelated descriptor, whether somebody holds the lock file of this path
bool kernel_says_locked(const std::string & directory, int path)
{
    auto name = directory + "/p" + std::to_string(path) + ".lock";
    int descriptor = real_open(name.c_str(), O_RDWR | O_CLOEXEC, 0);
    if (descriptor < 0)
        return false;
    bool locked = real_flock(descriptor, LOCK_EX | LOCK_NB) != 0;
    real_close(descriptor);
    return locked;
}

int open_descriptor_count()
{
    int count = 0;
    for (int descriptor = 0; descriptor < 64; ++descriptor)
        count += fcntl(descriptor, F_GETFD) != -1;
    return count;
}

} // namespace

SlotView replay_slots(rust::Slice<const SlotEvent> events)
{
    auto directory = ReplayDirectory::fresh();
    int before = open_descriptor_count();
    SlotView view{};
    {
        std::array<std::optional<PathLocks>, 3> slots;
        for (auto & event : events) {
            auto & slot = slots[event.slot];
            view.last_lock_succeeded = false;
            switch (event.action) {
            case SlotAction::Construct:
                slot.emplace();
                break;
            case SlotAction::Lock: {
                std::set<std::filesystem::path> paths;
                for (int path = 0; path < 2; ++path)
                    if (event.paths & (1 << path))
                        paths.insert(std::filesystem::path(directory) / ("p" + std::to_string(path)));
                view.last_lock_succeeded = slot->lockPaths(paths, "", false);
                break;
            }
            case SlotAction::DeleteFiles:
                slot->setDeletion(true);
                break;
            case SlotAction::Unlock:
                slot->unlock();
                break;
            case SlotAction::MoveConstruct:
                slot.emplace(std::move(*slots[event.other]));
                break;
            case SlotAction::MoveAssign:
                *slot = std::move(*slots[event.other]);
                break;
            case SlotAction::Destroy:
                slot.reset();
                break;
            default:
                abort();
            }
        }
        for (int path = 0; path < 2; ++path)
            view.locked.push_back(kernel_says_locked(directory, path));
        view.extra_descriptors = open_descriptor_count() - before;
    }
    view.leaked_descriptors = open_descriptor_count() - before;
    //VC: put the process back as it was, so the next replay does not see this one's leak
    for (int descriptor = 3; view.leaked_descriptors > 0 && descriptor < 64; ++descriptor) {
        char target[4096];
        auto link = "/proc/self/fd/" + std::to_string(descriptor);
        auto length = readlink(link.c_str(), target, sizeof target);
        if (length > 0 && std::string_view(target, length).starts_with(directory))
            real_close(descriptor);
    }
    ReplayDirectory::remove(directory);
    return view;
}

GuardView replay_guards(rust::Slice<const GuardEvent> events)
{
    auto directory = ReplayDirectory::fresh();
    auto name = directory + "/p0.lock";
    GuardView view{};
    {
        AutoCloseFD shared = openLockFile(name, true);
        AutoCloseFD exclusive = openLockFile(name, true);
        std::array<std::unique_ptr<FdLock>, 3> guards;
        for (auto & event : events) {
            auto & guard = guards[event.guard];
            if (event.create) {
                bool collector = event.guard == 2;
                guard = std::make_unique<FdLock>(
                    collector ? exclusive.get() : shared.get(), collector ? ltWrite : ltRead, event.wait, "");
            } else
                guard.reset();
        }
        for (auto & guard : guards)
            view.acquired.push_back(guard && guard->acquired);
        //VC: a third open file: shared fails when the exclusive side holds, exclusive fails when anybody holds
        int probe = real_open(name.c_str(), O_RDWR | O_CLOEXEC, 0);
        bool shared_free = real_flock(probe, LOCK_SH | LOCK_NB) == 0;
        real_flock(probe, LOCK_UN);
        bool all_free = real_flock(probe, LOCK_EX | LOCK_NB) == 0;
        real_close(probe);
        view.exclusively_held = !shared_free;
        view.shared_held = shared_free && !all_free;
    }
    ReplayDirectory::remove(directory);
    return view;
}
