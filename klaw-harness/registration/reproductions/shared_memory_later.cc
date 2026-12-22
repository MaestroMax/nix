//VC: not a klaw result. The second open happens while nothing is going on. Is a later transaction still safe
//VC: when a new process opens the database in the middle of it?   usage: shared_memory_later <directory> <second open: yes|no>
#include "nix/store/sqlite.hh"
#include "nix/util/util.hh"
#include <filesystem>
#include <iostream>
#include <memory>
#include <sqlite3.h>
#include <unistd.h>

using namespace nix;

static const char * reader = R"(python3 -c "
import sqlite3, sys
connection = sqlite3.connect(sys.argv[1], timeout=5)
try:
    print(sys.argv[2], 'rows:', connection.execute('select count(*) from t').fetchone()[0],
          'integrity:', connection.execute('pragma integrity_check').fetchall()[:2])
except Exception as error:
    print(sys.argv[2], 'error:', error)
" )";

int main(int argc, char ** argv)
{
    initLibUtil();
    std::filesystem::path path = std::filesystem::path(argv[1]) / "db.sqlite";
    SQLite first(path, {.useWAL = true});
    first.exec("pragma main.journal_mode = wal");
    first.exec("create table if not exists t (number integer, text text)");
    first.exec("create index if not exists i on t(text)");
    if (std::string(argv[2]) == "yes")
        SQLite second(path, SQLiteSettings{.useWAL = true});
    for (int batch = 0; batch < 20; ++batch) {
        SQLiteTxn transaction(first);
        for (int row = 0; row < 50; ++row)
            first.exec("insert into t values(" + std::to_string(row) + ", hex(randomblob(200)))");
        transaction.commit();
    }
    {
        SQLiteTxn transaction(first);
        first.exec("insert into t values(-1, 'last')");
        std::cout << "a new process opens the database during our transaction" << std::endl;
        system((reader + path.string() + " 'new process:' & sleep 1").c_str());
        try {
            transaction.commit();
            std::cout << "our commit: succeeded" << std::endl;
        } catch (Error & error) {
            std::cout << "our commit: " << error.what() << std::endl;
        }
    }
    sleep(1);
    system((reader + path.string() + " 'afterwards (1001 rows expected):'").c_str());
}
