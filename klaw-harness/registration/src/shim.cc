#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/build-result.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/realisation.hh"
#include "nix/store/sqlite.hh"
#include "nix/store/store-api.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include "nix/util/signature/local-keys.hh"
#include "nix/util/strings.hh"
#include <dlfcn.h>
#include <functional>
#include <memory>
#include <sqlite3.h>

using namespace nix;

//VC: thrown out of a nested sqlite call when the second connection would have to wait for the first one
struct IntruderMustWait
{};

//VC: state of the replaced sqlite entry points; calls are counted only while armed
struct Interposer
{
    bool armed = false;
    bool intruding = false;
    bool reached = false;
    int calls = 0;
    int target = -1;
    int fault = 0;
    int forced_error = 0;
    int busy_results = 0;
    std::function<void()> intruder;
} interposer;

static bool interposer_inside = false;

template<typename Function>
static Function real_function(const char * name)
{
    return reinterpret_cast<Function>(dlsym(RTLD_NEXT, name));
}

using ExecCallback = int (*)(void *, int, char **, char **);

//VC: sqlite calls its own public functions too, for example to load the schema; those calls must pass untouched
struct InsideSqlite
{
    bool outermost = !std::exchange(interposer_inside, true);
    ~InsideSqlite()
    {
        if (outermost)
            interposer_inside = false;
    }
};

static int real_exec(sqlite3 * database, const char * text, ExecCallback callback, void * argument, char ** message)
{
    static auto real = real_function<int (*)(sqlite3 *, const char *, ExecCallback, void *, char **)>("sqlite3_exec");
    InsideSqlite inside;
    return real(database, text, callback, argument, message);
}

//VC: returns the error to report instead of performing the call, or 0 to perform it
static int before_call(sqlite3 * database)
{
    interposer.forced_error = 0;
    if (!interposer.armed || interposer.intruding)
        return 0;
    if (interposer.calls++ != interposer.target)
        return 0;
    interposer.reached = true;
    switch (interposer.fault) {
    case 1:
        return interposer.forced_error = SQLITE_BUSY;
    case 2:
        return interposer.forced_error = SQLITE_FULL;
    case 3:
        //VC: sqlite may roll the whole transaction back by itself on a full disk
        real_exec(database, "rollback;", nullptr, nullptr, nullptr);
        return interposer.forced_error = SQLITE_FULL;
    case 4:
        interposer.intruding = true;
        try {
            interposer.intruder();
        } catch (...) {
            interposer.intruding = false;
            throw;
        }
        interposer.intruding = false;
    }
    return 0;
}

static int after_call(int result)
{
    if ((result & 0xff) == SQLITE_BUSY) {
        if (interposer.intruding)
            throw IntruderMustWait{};
        interposer.busy_results++;
    }
    return result;
}

extern "C" int sqlite3_step(sqlite3_stmt * statement)
{
    static auto real = real_function<int (*)(sqlite3_stmt *)>("sqlite3_step");
    if (interposer_inside)
        return real(statement);
    if (int forced = before_call(sqlite3_db_handle(statement)))
        return forced;
    int result;
    {
        InsideSqlite inside;
        result = real(statement);
    }
    return after_call(result);
}

extern "C" int
sqlite3_exec(sqlite3 * database, const char * text, ExecCallback callback, void * argument, char ** message)
{
    if (interposer_inside)
        return real_exec(database, text, callback, argument, message);
    if (!std::string_view(text).starts_with("rollback"))
        if (int forced = before_call(database))
            return forced;
    return after_call(real_exec(database, text, callback, argument, message));
}

extern "C" int sqlite3_errcode(sqlite3 * database)
{
    static auto real = real_function<int (*)(sqlite3 *)>("sqlite3_errcode");
    return interposer.forced_error ? interposer.forced_error : real(database);
}

extern "C" int sqlite3_extended_errcode(sqlite3 * database)
{
    static auto real = real_function<int (*)(sqlite3 *)>("sqlite3_extended_errcode");
    return interposer.forced_error ? interposer.forced_error : real(database);
}

//VC: one thread plays both connections, so waiting for the other one would never end
extern "C" int sqlite3_busy_timeout(sqlite3 * database, int)
{
    static auto real = real_function<int (*)(sqlite3 *, int)>("sqlite3_busy_timeout");
    return real(database, 0);
}

//VC: handleSQLiteBusy sleeps rand() % 100 milliseconds
extern "C" int rand()
{
    return 0;
}

//VC: explicit instantiation may name private members, so the shipped class stays untouched
template<auto Member>
struct PrivateAccess
{
    friend void invalidate_checked(LocalStore & store, const StorePath & path)
    {
        (store.*Member)(path);
    }
};
void invalidate_checked(LocalStore & store, const StorePath & path);
template struct PrivateAccess<&LocalStore::invalidatePathChecked>;

void nix_init(bool with_realisations)
{
    initLibStore(false);
    settings.getLocalSettings().getGCSettings().reservedSize = 0;
    if (with_realisations)
        experimentalFeatureSettings.set("experimental-features", "ca-derivations");
    verbosity = lvlError;
}

static const char * name_table[2][3] = {
    {"00000000000000000000000000000000-a", "11111111111111111111111111111111-b", "22222222222222222222222222222222-c"},
    {"22222222222222222222222222222222-a", "11111111111111111111111111111111-b", "00000000000000000000000000000000-c"},
};

struct Replay
{
    std::filesystem::path directory;
    AutoDelete cleanup;
    std::vector<StorePath> paths;
    bool with_files;
    ref<Store> first;
    std::shared_ptr<Store> second;
    sqlite3 * observer = nullptr;

    Replay(bool with_files, bool with_second, uint8_t name_order)
        : directory(createTempDir("/dev/shm", "nixklaw"))
        , cleanup(directory, true)
        , with_files(with_files)
        , first(openStore("local?root=" + directory.string()))
    {
        if (with_second)
            second = openStore("local?path-info-cache-size=0&root=" + directory.string()).get_ptr();
        for (auto name : name_table[name_order])
            paths.emplace_back(name);
        if (sqlite3_open_v2(
                (directory / "nix/var/nix/db/db.sqlite").c_str(), &observer, SQLITE_OPEN_READWRITE, nullptr)
            != SQLITE_OK)
            throw Error("observer cannot open the database");
    }

    ~Replay()
    {
        sqlite3_close(observer);
    }

    LocalStore & local(uint8_t which)
    {
        return dynamic_cast<LocalStore &>(which == 0 ? *first : *second);
    }

    uint8_t index_of(std::string_view text)
    {
        for (uint8_t i = 0; i < 3; ++i)
            if (text.ends_with(paths[i].to_string()))
                return i;
        throw Error("unknown path in the database");
    }

    uint8_t mask_of(const StorePathSet & set)
    {
        uint8_t mask = 0;
        for (auto & path : set)
            mask |= 1 << index_of(path.to_string());
        return mask;
    }

    static uint8_t signature_mask(const std::set<Signature> & signatures)
    {
        uint8_t mask = 0;
        for (auto & signature : signatures)
            mask |= 1 << (signature.keyName.back() - '0');
        return mask;
    }

    static Signature signature_number(uint8_t number)
    {
        return Signature{.keyName = "key" + std::to_string(number), .sig = std::string(64, 'x')};
    }

    //VC: the hash and size encode the reference mask, so equal events carry equal information
    ValidPathInfo describe(uint8_t path, uint8_t references)
    {
        ValidPathInfo info{
            paths[path],
            UnkeyedValidPathInfo(*first, hashString(HashAlgorithm::SHA256, "content " + std::to_string(references)))};
        info.narSize = 1 + references;
        info.registrationTime = 1000;
        for (int i = 0; i < 3; ++i)
            if (references & (1 << i))
                info.references.insert(paths[i]);
        return info;
    }

    void perform(LocalStore & store, const Operation & operation)
    {
        switch (operation.kind) {
        case 1:
        case 2: {
            ValidPathInfos infos;
            infos.insert_or_assign(paths[operation.path], describe(operation.path, operation.references));
            if (operation.kind == 2)
                infos.insert_or_assign(paths[operation.other], describe(operation.other, operation.other_references));
            if (with_files)
                for (auto & [path, _] : infos)
                    createDirs(store.toRealPath(path));
            store.registerValidPaths(infos);
            break;
        }
        case 3:
            invalidate_checked(store, paths[operation.path]);
            break;
        case 4:
            store.addSignatures(paths[operation.path], {signature_number(operation.references)});
            break;
        case 5:
            deletePath(store.toRealPath(paths[operation.path]));
            break;
        case 6:
            if (store.verifyStore(false, NoRepair))
                throw UsageError("verify reported errors");
            break;
        case 7:
            store.registerDrvOutputUnchecked(Realisation{
                {.outPath = paths[operation.path], .signatures = {signature_number(operation.references)}},
                DrvOutput{StorePath("33333333333333333333333333333333-d.drv"), "out"}});
            break;
        }
    }

    uint8_t outcome_of(LocalStore & store, const Operation & operation)
    {
        try {
            perform(store, operation);
            return 0;
        } catch (InvalidPath &) {
            return 1;
        } catch (BuildError &) {
            return 2;
        } catch (PathInUse &) {
            return 3;
        } catch (SQLiteError &) {
            return 4;
        } catch (UsageError &) {
            return 6;
        } catch (Error &) {
            return 5;
        }
    }

    template<typename Row>
    void select(const char * text, Row && row)
    {
        sqlite3_stmt * statement;
        if (sqlite3_prepare_v2(observer, text, -1, &statement, nullptr) != SQLITE_OK)
            throw Error("observer cannot read: %s", sqlite3_errmsg(observer));
        while (sqlite3_step(statement) == SQLITE_ROW)
            row(statement);
        sqlite3_finalize(statement);
    }

    static std::string text_column(sqlite3_stmt * statement, int column)
    {
        auto text = (const char *) sqlite3_column_text(statement, column);
        return text ? text : "";
    }

    //VC: read the tables directly, without nix code
    View database_view(bool with_realisations)
    {
        View view{};
        select("select path, narSize, sigs from ValidPaths", [&](sqlite3_stmt * row) {
            auto i = index_of(text_column(row, 0));
            view.valid |= 1 << i;
            view.content[i] = sqlite3_column_int(row, 1);
            view.signatures[i] =
                signature_mask(Signature::parseMany(tokenizeString<StringSet>(text_column(row, 2), " ")));
        });
        select(
            "select a.path, b.path from Refs join ValidPaths a on referrer = a.id join ValidPaths b on reference = b.id",
            [&](sqlite3_stmt * row) {
                auto from = index_of(text_column(row, 0)), to = index_of(text_column(row, 1));
                view.references[from] |= 1 << to;
                view.referrers[to] |= 1 << from;
            });
        if (with_realisations)
            select("select outputPath, signatures from BuildTraceV3", [&](sqlite3_stmt * row) {
                view.realisation_rows++;
                view.realisation_outputs |= 1 << index_of(text_column(row, 0));
                view.realisation_signatures |=
                    signature_mask(Signature::parseMany(tokenizeString<StringSet>(text_column(row, 1), " ")));
            });
        return view;
    }

    //VC: ask a store object through its public interface
    View store_view(LocalStore & store)
    {
        View view{};
        for (int i = 0; i < 3; ++i) {
            if (store.isValidPath(paths[i])) {
                view.valid |= 1 << i;
                auto info = store.queryPathInfo(paths[i]);
                view.references[i] = mask_of(info->references);
                view.content[i] = info->narSize;
                view.signatures[i] = signature_mask(info->sigs);
            }
            StorePathSet referrers;
            store.queryReferrers(paths[i], referrers);
            view.referrers[i] = mask_of(referrers);
        }
        return view;
    }

    uint8_t files_present()
    {
        uint8_t mask = 0;
        for (int i = 0; i < 3; ++i)
            mask |= pathExists(local(0).toRealPath(paths[i])) << i;
        return mask;
    }
};

rust::Vec<Report> replay(rust::Slice<const Event> events, bool with_files, bool with_second, bool observe_between, uint8_t name_order)
{
    Replay run(with_files, with_second, name_order);
    bool with_realisations = experimentalFeatureSettings.isEnabled(Xp::CaDerivations);
    rust::Vec<Report> reports;
    for (size_t position = 0; position < events.size(); ++position) {
        auto & event = events[position];
        Report report{};
        interposer = Interposer{};
        interposer.fault = event.fault;
        interposer.target = event.fault ? event.call : -1;
        interposer.intruder = [&] { report.intruder_outcome = run.outcome_of(run.local(1), event.intruder); };
        interposer.armed = true;
        try {
            report.outcome = run.outcome_of(run.local(event.store), event.operation);
        } catch (IntruderMustWait &) {
            report.intruder_blocked = true;
        }
        interposer.armed = false;
        interposer.forced_error = 0;
        report.reached = interposer.reached;
        report.calls = interposer.calls;
        report.busy_results = interposer.busy_results;
        report.database = run.database_view(with_realisations);
        report.files = with_files ? run.files_present() : 0;
        report.observed = observe_between || position + 1 == events.size();
        if (report.observed) {
            report.first = run.store_view(run.local(0));
            report.second = with_second ? run.store_view(run.local(1)) : report.database;
        }
        reports.push_back(report);
    }
    return reports;
}
