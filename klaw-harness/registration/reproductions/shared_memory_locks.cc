//VC: not a klaw result. Opening the same database twice in one process: does the second open drop the locks of the first?
//VC: usage: shared_memory_locks <directory> <second open: yes|no>
#include "nix/util/util.hh"
#include "nix/store/sqlite.hh"
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <memory>
#include <sqlite3.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

using namespace nix;

//VC: count the POSIX locks that this process holds on a file, from /proc/locks
static int locks_held_on(const std::filesystem::path & path)
{
    struct stat status;
    stat(path.c_str(), &status);
    std::ifstream locks("/proc/locks");
    std::string line;
    int count = 0;
    while (std::getline(locks, line))
        if (line.find("POSIX") != std::string::npos && line.find(" " + std::to_string(getpid()) + " ") != std::string::npos
            && line.find(":" + std::to_string(status.st_ino) + " ") != std::string::npos)
            count++;
    return count;
}

//VC: a separate process, with plain sqlite and no nix code, tries to write one row
static int write_from_another_process(const std::filesystem::path & path)
{
    auto command = "python3 -c \"import sqlite3,sys\nc=sqlite3.connect(sys.argv[1],timeout=1)\n"
                   "c.execute('insert into t values(\\\"other process\\\")')\nc.commit()\" "
                   + path.string() + " 2>&1 | tail -1";
    return system(command.c_str());
}

int main(int argc, char ** argv)
{
    initLibUtil();
    std::filesystem::path path = std::filesystem::path(argv[1]) / "db.sqlite";
    SQLite first(path, {.useWAL = true});
    first.exec("pragma main.journal_mode = wal");
    first.exec("create table if not exists t (writer text)");
    {
        SQLiteTxn transaction(first);
        first.exec("insert into t values('first connection')");
        std::cout << "locks on -shm during the transaction: " << locks_held_on(path.string() + "-shm") << "\n";
        std::unique_ptr<SQLite> second;
        if (std::string(argv[2]) == "yes")
            second = std::make_unique<SQLite>(path, SQLiteSettings{.useWAL = true});
        std::cout << "locks on -shm after the second open:  " << locks_held_on(path.string() + "-shm") << std::endl;
        std::cout << "another process writes: " << std::flush;
        write_from_another_process(path);
        std::cout << "(no text above means it succeeded)" << std::endl;
        try {
            transaction.commit();
            std::cout << "our commit: succeeded\n";
        } catch (Error & error) {
            std::cout << "our commit: " << error.what() << "\n";
        }
    }
    std::cout << std::flush;
    system(("python3 -c \"import sqlite3,sys\nc=sqlite3.connect(sys.argv[1])\nprint('rows:',c.execute('select * from t').fetchall())\n"
            "print('integrity:',c.execute('pragma integrity_check').fetchall())\" " + path.string() + " 2>&1 | tail -3").c_str());
}
