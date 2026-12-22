#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/globals.hh"
#include "nix/store/pathlocks.hh"
#include "nix/store/store-api.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include "nix/util/serialise.hh"
#include <memory>

using namespace nix;

void nix_init()
{
    initLibStore(false);
}

rust::Vec<uint8_t> replay_locks(rust::Slice<const LockEvent> events)
{
    auto directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(directory, true);
    //VC: flock belongs to the open file, so two PathLocks in one process conflict exactly like two processes
    std::unique_ptr<PathLocks> parties[2];
    rust::Vec<uint8_t> out;
    for (auto & event : events) {
        auto & party = parties[event.party];
        if (event.paths == 0) {
            party.reset();
            out.push_back(2);
            continue;
        }
        std::set<std::filesystem::path> paths;
        for (int i = 0; i < 2; ++i)
            if (event.paths & (1 << i))
                paths.insert(directory / ("p" + std::to_string(i)));
        party = std::make_unique<PathLocks>();
        bool locked = party->lockPaths(paths, "", false);
        party->setDeletion(event.delete_files);
        if (!locked)
            party.reset();
        out.push_back(locked);
    }
    return out;
}

bool store_smoke()
{
    auto directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(directory, true);
    auto store = openStore("local?root=" + directory.string());
    StringSource source{std::string_view("hello")};
    auto path = store->addToStoreFromDump(
        source, "hello", FileSerialisationMethod::Flat, ContentAddressMethod::Raw::Text, HashAlgorithm::SHA256);
    return store->isValidPath(path);
}
