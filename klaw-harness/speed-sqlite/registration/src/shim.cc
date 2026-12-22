#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include "nix/util/config-global.hh"
#include <sqlite3.h>

using namespace nix;

static const StorePath paths[] = {
    StorePath{"00000000000000000000000000000000-zero"},
    StorePath{"11111111111111111111111111111111-one"},
    StorePath{"22222222222222222222222222222222-two"},
};

void nix_init()
{
    initLibStore(false);
    //VC: no 8 MB reserve file per replay
    globalConfig.set("gc-reserved-space", "0");
}

//VC: a description of one path without a content address, so that nix does not look at any file
static ValidPathInfo describe(const Store & store, int path, uint8_t references)
{
    ValidPathInfo info{paths[path], UnkeyedValidPathInfo{store, Hash{HashAlgorithm::SHA256}}};
    info.narSize = 1;
    for (int i = 0; i < 3; ++i)
        if (references & (1 << i))
            info.references.insert(paths[i]);
    return info;
}

//VC: read all rows through a connection that shares nothing with the two stores
static Snapshot observe(SQLite & database, bool succeeded)
{
    Snapshot seen{};
    seen.succeeded = succeeded;
    auto index = [](const std::string & path) {
        for (int i = 0; i < 3; ++i)
            if (path.ends_with(std::string(paths[i].to_string())))
                return i;
        abort();
    };
    SQLiteStmt valid{database, "select path from ValidPaths"};
    for (auto use = valid.use(); use.next();)
        seen.valid |= 1 << index(use.getStr(0));
    SQLiteStmt references{
        database, "select a.path, b.path from Refs join ValidPaths a on a.id = referrer join ValidPaths b on b.id = reference"};
    for (auto use = references.use(); use.next();)
        seen.references[index(use.getStr(0))] |= 1 << index(use.getStr(1));
    SQLiteStmt broken{database, "pragma foreign_key_check"};
    seen.dangling = broken.use().next();
    return seen;
}

rust::Vec<Snapshot> replay(rust::Slice<const Event> events)
{
    auto directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(directory, true);
    auto address = "local?root=" + directory.string();
    ref<Store> parties[] = {openStore(address), openStore(address)};
    SQLite reader{directory / "nix/var/nix/db/db.sqlite", {.mode = SQLiteOpenMode::NoCreate, .useWAL = true}};
    rust::Vec<Snapshot> out;
    for (auto & event : events) {
        auto & store = dynamic_cast<LocalStore &>(*parties[event.party]);
        bool succeeded = true;
        try {
            if (event.remove) {
                store.invalidatePathChecked(paths[event.path]);
            } else {
                ValidPathInfos infos;
                infos.insert_or_assign(paths[event.path], describe(store, event.path, event.references));
                if (event.companion < 3)
                    infos.insert_or_assign(paths[event.companion], describe(store, event.companion, 0));
                store.registerValidPaths(infos);
            }
        } catch (InvalidPath &) {
            succeeded = false;
        } catch (PathInUse &) {
            succeeded = false;
        }
        out.push_back(observe(reader, succeeded));
    }
    return out;
}
