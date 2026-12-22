//VC: usage: write_all FINISHED_STORE NEW_STORE_DIRECTORY
//VC: adds every path of a finished store to a new store, in the original order: derivations through addToStoreFromDump, as the
//VC: evaluator does, and other paths by registration only. Prints CPU and wall seconds of that loop.
//VC: compile with -DDEFER against the build that can share one transaction
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include <chrono>
#include <iostream>
#include <sys/resource.h>

using namespace nix;

static double cpu_seconds()
{
    struct rusage usage;
    getrusage(RUSAGE_SELF, &usage);
    auto seconds = [](timeval time) { return time.tv_sec + time.tv_usec / 1e6; };
    return seconds(usage.ru_utime) + seconds(usage.ru_stime);
}

int main(int, char ** arguments)
{
    initLibStore(false);
    std::filesystem::path finished = arguments[1];
    auto source = openStore("local?root=" + finished.string());
    std::vector<std::pair<ref<const ValidPathInfo>, std::string>> entries;
    {
        SQLite database{finished / "nix/var/nix/db/db.sqlite", {.mode = SQLiteOpenMode::NoCreate, .useWAL = true}};
        SQLiteStmt query{database, "select path from ValidPaths order by id"};
        for (auto use = query.use(); use.next();) {
            auto info = source->queryPathInfo(source->parseStorePath(use.getStr(0)));
            entries.emplace_back(
                info, info->path.isDerivation() ? readFile(finished / ("nix/store/" + std::string(info->path.to_string()))) : "");
        }
    }
    auto store = openStore("local?root=" + std::string(arguments[2]));
    auto & local = dynamic_cast<LocalStore &>(*store);
    auto start = std::chrono::steady_clock::now();
    auto before = cpu_seconds();
    {
#ifdef DEFER
        DeferredRegistrations deferred(*store);
#endif
        for (auto & [info, contents] : entries) {
            if (!info->path.isDerivation()) {
                local.registerValidPath(*info);
                continue;
            }
            StringSource dump{contents};
            auto path = store->addToStoreFromDump(
                dump, info->path.name(), FileSerialisationMethod::Flat, ContentAddressMethod::Raw::Text,
                HashAlgorithm::SHA256, info->references);
            if (path != info->path)
                throw Error("different path");
        }
#ifdef DEFER
        deferred.finish();
#endif
    }
    std::chrono::duration<double> wall = std::chrono::steady_clock::now() - start;
    std::cout << cpu_seconds() - before << " " << wall.count() << " " << entries.size() << "\n";
}
