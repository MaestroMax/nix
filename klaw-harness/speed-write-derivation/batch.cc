//VC: usage: batch FINISHED_STORE_ROOT STATE_PARENT BATCH_SIZE...
//VC: registers every path of a finished store into a new database, BATCH_SIZE paths per transaction, and reports CPU and wall time.
//VC: the .drv files already exist, so this measures registration alone (SQLite, reading and checking each .drv)
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include <iostream>
#include <sys/resource.h>
using namespace nix;

static double cpu_seconds()
{
    rusage usage;
    getrusage(RUSAGE_SELF, &usage);
    return usage.ru_utime.tv_sec + usage.ru_stime.tv_sec + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) / 1e6;
}

int main(int count, char ** arguments)
{
    initLibStore(false);
    std::string root = arguments[1];
    auto finished = openStore("local?root=" + root);
    auto all = finished->queryAllValidPaths();
    auto sorted = finished->topoSortPaths(all);
    std::vector<ValidPathInfo> infos;
    for (auto path = sorted.rbegin(); path != sorted.rend(); ++path)
        infos.push_back(*finished->queryPathInfo(*path));
    std::cout << infos.size() << " paths\n";
    for (int index = 3; index < count; ++index) {
        size_t batch_size = std::stoul(arguments[index]);
        auto state = createTempDir(arguments[2], "state");
        auto store = openStore("local?root=" + root + "&state=" + state.string());
        auto & local = dynamic_cast<LocalStore &>(*store);
        double cpu = cpu_seconds();
        auto start = std::chrono::steady_clock::now();
        ValidPathInfos batch;
        for (size_t i = 0; i < infos.size(); ++i) {
            batch.insert_or_assign(infos[i].path, infos[i]);
            if (batch.size() == batch_size || i + 1 == infos.size()) {
                local.registerValidPaths(batch);
                batch.clear();
            }
        }
        double wall = std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count();
        auto wal = std::filesystem::file_size(state / "db/db.sqlite-wal");
        printf("batch %5zu: cpu %.3f s, wall %.3f s, %.0f us cpu per path, log file %.0f MB\n",
            batch_size, cpu_seconds() - cpu, wall, 1e6 * (cpu_seconds() - cpu) / infos.size(), wal / 1e6);
    }
}
