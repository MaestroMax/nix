#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-settings.hh"
#include "nix/store/local-store.hh"
#include "nix/store/realisation.hh"
#include "nix/store/derivations.hh"
#include "nix/store/sqlite.hh"
#include "nix/store/store-open.hh"
#include "nix/util/archive.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include <memory>

using namespace nix;

struct Object
{
    std::string content;
    std::optional<ValidPathInfo> info;
};

struct SilentLogger : Logger
{
    void log(Verbosity, std::string_view) noexcept override {}
    void logEI(const ErrorInfo &) noexcept override {}
};

static SilentLogger silent_logger;
static std::vector<Object> graphs[3];
static std::filesystem::path template_directory;

static std::shared_ptr<LocalStore> open_store(const std::filesystem::path & directory)
{
    std::shared_ptr<Store> store = openStore("local?root=" + directory.string());
    return std::dynamic_pointer_cast<LocalStore>(store);
}

//VC: describe a flat file object without registering it anywhere
static Object make_object(
    Store & store, const StorePath & path, const std::string & content, const StorePathSet & references, std::optional<StorePath> deriver)
{
    auto file = template_directory / "content";
    writeFile(file, content);
    HashSink sink{HashAlgorithm::SHA256};
    dumpPath(file, sink);
    auto hash = sink.finish();
    ValidPathInfo info{path, UnkeyedValidPathInfo(store, hash.hash)};
    info.narSize = hash.numBytesDigested;
    info.references = references;
    info.deriver = deriver;
    info.registrationTime = 1;
    return {content, info};
}

void nix_init(rust::Str derivation_root)
{
    initLibStore(false);
    settings.getLocalSettings().buildUsersGroup = "";
    settings.getLocalSettings().getGCSettings().reservedSize = 0;
    experimentalFeatureSettings.experimentalFeatures.get().insert(Xp::CaDerivations);
    logger = &silent_logger;
    template_directory = createTempDir("/dev/shm", "nixklaw-template");
    open_store(template_directory / "empty").reset();

    std::filesystem::path root{std::string(derivation_root)};
    auto store = open_store(root);
    std::map<std::string, std::vector<StorePath>> by_name;
    for (auto & path : store->queryAllValidPaths())
        by_name[std::string(path.name())].push_back(path);
    auto existing = [&](const StorePath & path) {
        return make_object(
            *store, path, readFile(root / "nix/store" / path.to_string()), store->queryPathInfo(path)->references, std::nullopt);
    };
    auto output = [&](const StorePath & derivation, const StorePathSet & references) {
        auto path = *store->queryStaticPartialDerivationOutputMap(derivation).at("out");
        return make_object(*store, path, "output of " + std::string(derivation.to_string()), references, derivation);
    };

    auto source = by_name.at("source")[0], one = by_name.at("one.drv")[0], two = by_name.at("two.drv")[0];
    auto & build = graphs[0];
    build = {existing(source), existing(one), output(one, {source}), existing(two)};
    build.push_back(output(two, {build[2].info->path}));
    build.push_back(existing(by_name.at("fixed.drv")[0]));
    build.push_back(existing(by_name.at("fixed.drv")[1]));
    build.push_back(output(build[5].info->path, {}));

    auto named = [&](const std::string & name, const StorePathSet & references) {
        StorePath path{hashString(HashAlgorithm::SHA256, name).to_string(HashFormat::Nix32, false).substr(0, 32) + "-" + name};
        return make_object(*store, path, name, references, std::nullopt);
    };
    auto & diamond = graphs[1];
    diamond.push_back(named("leaf", {}));
    diamond.push_back(named("left", {diamond[0].info->path}));
    diamond.push_back(named("right", {diamond[0].info->path}));
    diamond.push_back(named("top", {diamond[1].info->path, diamond[2].info->path}));

    auto floating = by_name.at("floating.drv")[0];
    graphs[2] = {existing(floating), named("floating", {})};
    graphs[2][1].info->deriver = floating;
}

Outcome collect_once(const Scenario & scenario)
{
    auto directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(directory, true);
    std::filesystem::copy(template_directory / "empty", directory, std::filesystem::copy_options::recursive);
    auto & gc_settings = settings.getLocalSettings().getGCSettings();
    gc_settings.keepOutputs = scenario.keep_outputs;
    gc_settings.keepDerivations = scenario.keep_derivations;
    auto & objects = graphs[scenario.graph];
    auto real_store = directory / "nix/store";
    Outcome outcome{};

    auto store = open_store(directory);
    //VC: tmpfs lists the newest file first, so the creation order decides the order of the search
    ValidPathInfos infos;
    for (size_t position = 0; position < objects.size(); ++position) {
        size_t index = scenario.reversed ? objects.size() - 1 - position : position;
        if (!(scenario.valid & (1 << index)))
            continue;
        writeFile(real_store / objects[index].info->path.to_string(), objects[index].content);
        infos.insert_or_assign(objects[index].info->path, *objects[index].info);
    }
    store->registerValidPaths(infos);
    if (scenario.graph == 2 && scenario.valid == 3)
        store->registerDrvOutput(Realisation{{.outPath = objects[1].info->path}, DrvOutput{objects[0].info->path, "out"}}, NoCheckSigs);
    for (size_t index = 0; index < objects.size(); ++index)
        if (scenario.roots & (1 << index))
            std::filesystem::create_symlink(
                store->printStorePath(objects[index].info->path), directory / "nix/var/nix/gcroots" / std::to_string(index));

    GCOptions options;
    if (scenario.specific) {
        GCOptions::SpecificPaths chosen;
        for (size_t index = 0; index < objects.size(); ++index)
            if (scenario.chosen & (1 << index))
                chosen.paths.insert(objects[index].info->path);
        chosen.deleteReferrers = scenario.delete_referrers;
        options.pathsToDelete = chosen;
    }
    options.ignoreLiveness = scenario.ignore_liveness;
    auto to_mask = [&](const StringSet & paths) {
        uint16_t mask = 0;
        for (size_t index = 0; index < objects.size(); ++index)
            if (paths.contains(store->printStorePath(objects[index].info->path)))
                mask |= 1 << index;
        return mask;
    };
    {
        GCResults results;
        options.action = GCOptions::gcReturnDead;
        store->collectGarbage(options, results);
        outcome.reported_dead = to_mask(results.paths);
    }
    try {
        GCResults results;
        options.action = scenario.must_delete ? GCOptions::gcDeleteSpecific : GCOptions::gcDeleteDead;
        store->collectGarbage(options, results);
    } catch (std::exception & error) {
        outcome.failed = true;
    }
    SQLite database(directory / "nix/var/nix/db/db.sqlite", {.mode = SQLiteOpenMode::NoCreate, .useWAL = true});
    SQLiteStmt query(database, "select 1 from ValidPaths where path = ?;");
    for (size_t index = 0; index < objects.size(); ++index) {
        if (pathExists(real_store / objects[index].info->path.to_string()))
            outcome.on_disk |= 1 << index;
        if (query.use().apply(store->printStorePath(objects[index].info->path)).next())
            outcome.valid |= 1 << index;
    }
    return outcome;
}
