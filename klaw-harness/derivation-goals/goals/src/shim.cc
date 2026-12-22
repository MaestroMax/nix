#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/build.hh"
#include "nix/store/derivations.hh"
#include "nix/store/derivation/aterm.hh"
#include "nix/store/downstream-placeholder.hh"
#include "nix/store/gc-store.hh"
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/outputs-query.hh"
#include "nix/store/store-api.hh"
#include "nix/store/store-open.hh"
#include "nix/util/config-global.hh"
#include "nix/util/file-system.hh"
#include "nix/util/logging.hh"
#include "nix/util/terminal.hh"
#include "nix/util/util.hh"
#include <fstream>
#include <filesystem>
#include <memory>
#include <sys/stat.h>

using namespace nix;

namespace {

const std::string output_names[2] = {"out", "dev"};
enum Kind { InputAddressed = 0, Fixed = 1, Floating = 2, Impure = 3, DynamicInputAddressed = 4, DynamicFloating = 5 };
enum Action { BuildNormal = 0, BuildCheck = 1, BuildRepair = 2, DeleteOutput = 3, CorruptOutput = 4 };

//VC: only shell builtins, because PATH is empty
const std::string build_script = R"SCRIPT(
count=0
while read -r entry; do [ "$entry" = "$nodeName" ] && count=$((count+1)); done < "$logFile"
echo "$nodeName" >> "$logFile"
value=""
for path in $inputPaths; do line=""; read -r line < "$path"; value="$value$line,"; done
[ "$failing" = 1 ] && exit 1
mark=""
[ "$impureNode" = 1 ] && mark="#$count"
for output in $outputNames; do eval "target=\$$output"; printf '%s' "$nodeName.$output$mark($value)" > "$target"; done
exit 0
)SCRIPT";
const std::string fixed_script = R"SCRIPT(
echo "$nodeName" >> "$logFile"
for path in $inputPaths; do line=""; read -r line < "$path"; done
[ "$failing" = 1 ] && exit 1
printf '%s' "$nodeName.out" > "$out"
)SCRIPT";
const std::string producer_script = R"SCRIPT(
echo "$nodeName" >> "$logFile"
read -r content < "$contentFile"
printf '%s' "$content" > "$out"
)SCRIPT";

//VC: what later nodes and requests need to know about one written derivation
struct Written
{
    ref<const SingleDerivedPath> derivation_path = makeConstantStorePathRef(StorePath::dummy);
    std::optional<Derivation> derivation;
};

struct Replay
{
    std::filesystem::path directory;
    std::filesystem::path log_file;
    bool separate_evaluation_store;
    std::shared_ptr<Store> store, evaluation_store;
    std::vector<Written> written;
    std::vector<uint8_t> output_counts;

    //VC: a new store object per step acts like a new process: no temporary roots or caches survive
    void open()
    {
        auto base = directory.string();
        store = evaluation_store = nullptr;
        //VC: logical and physical store directory are the same, so builds need no sandbox
        store = openStore("local?store=" + base + "/store&state=" + base + "/state&log=" + base + "/log").get_ptr();
        evaluation_store = separate_evaluation_store
                               ? openStore(
                                     "local?store=" + base + "/store&real=" + base + "/evaluation/store&state=" + base
                                     + "/evaluation/state&log=" + base + "/evaluation/log")
                                     .get_ptr()
                               : store;
    }

    //VC: name order decides the order in which the worker wakes goals
    std::string node_name(size_t index, bool reverse) const
    {
        return std::string(1, char(reverse ? 'z' - index : 'a' + index));
    }

    SingleDerivedPath::Built output_reference(size_t node, size_t output)
    {
        return {written[node].derivation_path, output_names[output]};
    }

    //VC: same as the evaluator: a static path if it is known, otherwise a placeholder
    std::string output_string(size_t node, size_t output)
    {
        auto reference = output_reference(node, output);
        if (std::holds_alternative<SingleDerivedPath::Opaque>(written[node].derivation_path->raw())) {
            auto paths = outputsAndOptPaths(*written[node].derivation, *store);
            if (auto & path = paths.at(output_names[output]).second)
                return store->printStorePath(*path);
        }
        return DownstreamPlaceholder::fromSingleDerivedPathBuilt(reference).render();
    }

    void write_node(size_t index, const Node & node, const Configuration & configuration)
    {
        auto name = node_name(index, configuration.reverse_names);
        Derivation derivation{.platform = settings.thisSystem.get(), .builder = "/bin/sh", .name = name};
        size_t output_count = node.kind == Fixed ? 1 : node.outputs;
        output_counts.push_back(output_count);
        std::string names, inputs;
        for (auto & need : node.needs) {
            derivation.inputs.insert(SingleDerivedPath{output_reference(need.node, need.output)});
            inputs += output_string(need.node, need.output) + " ";
        }
        for (size_t output = 0; output < output_count; ++output) {
            auto & output_name = output_names[output];
            names += output_name + " ";
            auto method = ContentAddressMethod::Raw::NixArchive;
            switch (node.kind) {
            case InputAddressed:
            case DynamicInputAddressed:
                derivation.outputs.insert_or_assign(output_name, DerivationOutput::Deferred{});
                derivation.env[output_name] = "";
                break;
            case Fixed:
                derivation.outputs.insert_or_assign(
                    output_name,
                    DerivationOutput::CAFixed{
                        {ContentAddressMethod::Raw::Flat, hashString(HashAlgorithm::SHA256, name + ".out")}});
                derivation.env[output_name] = "";
                break;
            case Impure:
                derivation.outputs.insert_or_assign(output_name, DerivationOutput::Impure{method, HashAlgorithm::SHA256});
                derivation.env[output_name] = hashPlaceholder(output_name);
                break;
            default:
                derivation.outputs.insert_or_assign(output_name, DerivationOutput::CAFloating{method, HashAlgorithm::SHA256});
                derivation.env[output_name] = hashPlaceholder(output_name);
            }
        }
        derivation.args = {"-c", node.kind == Fixed ? fixed_script : build_script};
        derivation.env["nodeName"] = name;
        derivation.env["logFile"] = log_file.string();
        derivation.env["inputPaths"] = inputs;
        derivation.env["outputNames"] = names;
        derivation.env["failing"] = configuration.failing_node == index ? "1" : "0";
        derivation.env["impureNode"] = node.kind == Impure ? "1" : "0";
        fillInOutputPaths(derivation, *evaluation_store);

        if (node.kind != DynamicInputAddressed && node.kind != DynamicFloating) {
            auto path = evaluation_store->writeDerivation(derivation);
            written.push_back({makeConstantStorePathRef(path), derivation});
            return;
        }
        //VC: a producer derivation whose output is the text of the derivation above
        Derivation producer{.platform = settings.thisSystem.get(), .builder = "/bin/sh", .name = name + ".drv"};
        for (auto & input : derivation.inputs)
            producer.inputs.insert(SingleDerivedPath::Opaque{input.getBaseStorePath()});
        producer.outputs.insert_or_assign(
            "out", DerivationOutput::CAFloating{ContentAddressMethod::Raw::Text, HashAlgorithm::SHA256});
        producer.args = {"-c", producer_script};
        producer.env["out"] = hashPlaceholder("out");
        producer.env["nodeName"] = name + "-producer";
        producer.env["logFile"] = log_file.string();
        //VC: read from a file, because the builder rewrites output placeholders in environment values
        auto content_file = directory / (name + "-content");
        writeFile(content_file, unparse(derivation, *store));
        producer.env["contentFile"] = content_file.string();
        fillInOutputPaths(producer, *evaluation_store);
        auto path = evaluation_store->writeDerivation(producer);
        written.push_back(
            {make_ref<const SingleDerivedPath>(SingleDerivedPath::Built{makeConstantStorePathRef(path), "out"}),
             derivation});
    }

    std::vector<std::string> log_lines() const
    {
        std::ifstream stream(log_file);
        std::vector<std::string> lines;
        for (std::string line; std::getline(stream, line);)
            lines.push_back(line);
        return lines;
    }

    //VC: "" if the path is not valid in the build store
    std::string content_of(const StorePath & path)
    {
        if (!store->isValidPath(path))
            return "";
        return readFile(store->printStorePath(path));
    }

    //VC: where the output currently is, or nothing if it is not known
    std::optional<StorePath> locate(size_t node, size_t output)
    {
        try {
            return resolveDerivedPath(*store, SingleDerivedPath{output_reference(node, output)}, &*evaluation_store);
        } catch (Error &) {
            return std::nullopt;
        }
    }

    DerivedPath request_path(const Want & want)
    {
        OutputsSpec outputs = OutputsSpec::All{};
        if (want.outputs != 0) {
            StringSet names;
            for (int output = 0; output < 2; ++output)
                if (want.outputs & (1 << output))
                    names.insert(output_names[output]);
            outputs = OutputsSpec::Names{std::move(names)};
        }
        return DerivedPath::Built{written[want.node].derivation_path, outputs};
    }

    Outcome run(const Step & step)
    {
        Outcome outcome;
        auto lines_before = log_lines().size();
        if (step.action == DeleteOutput || step.action == CorruptOutput) {
            for (auto & want : step.wants)
                for (int output = 0; output < 2; ++output)
                    if (want.outputs & (1 << output)) {
                        auto path = locate(want.node, output).value();
                        auto file = store->printStorePath(path);
                        if (step.action == DeleteOutput) {
                            GCOptions options{.action = GCOptions::gcDeleteSpecific, .ignoreLiveness = true};
                            options.pathsToDelete = GCOptions::SpecificPaths{.paths = {path}, .deleteReferrers = true};
                            GCResults collected;
                            dynamic_cast<GcStore &>(*store).collectGarbage(options, collected);
                            if (store->isValidPath(path))
                                throw Error("harness: could not delete '%s'", file);
                        } else {
                            chmod(file.c_str(), 0644);
                            writeFile(file, "corrupt");
                            chmod(file.c_str(), 0444);
                        }
                    }
        } else {
            std::vector<DerivedPath> requests;
            for (auto & want : step.wants)
                requests.push_back(request_path(want));
            auto mode = step.action == BuildCheck ? bmCheck : step.action == BuildRepair ? bmRepair : bmNormal;
            try {
                auto results = store->getBuilder(evaluation_store)->buildPathsWithResults(requests, mode);
                for (auto & result : results) {
                    WantResult want_result;
                    for (size_t index = 0; index < requests.size(); ++index)
                        if (requests[index] == result.path)
                            want_result.want = index;
                    if (auto * success = result.tryGetSuccess()) {
                        want_result.success = true;
                        want_result.status = uint8_t(success->status);
                        for (auto & [name, realisation] : success->builtOutputs)
                            want_result.outputs.push_back(
                                NamedContent{uint8_t(name == "out" ? 0 : 1), content_of(realisation.outPath)});
                    } else
                        want_result.message = filterANSIEscapes(result.tryGetFailure()->msg(), true);
                    outcome.results.push_back(std::move(want_result));
                }
            } catch (Error & error) {
                outcome.thrown = filterANSIEscapes(error.msg(), true);
            }
        }
        auto lines = log_lines();
        for (size_t line = lines_before; line < lines.size(); ++line)
            outcome.built.push_back(lines[line]);
        for (auto & path : store->queryAllValidPaths())
            if (!path.isDerivation())
                outcome.valid_contents.push_back(content_of(path));
        std::sort(outcome.valid_contents.begin(), outcome.valid_contents.end());
        for (size_t node = 0; node < written.size(); ++node)
            for (size_t output = 0; output < output_counts[node]; ++output) {
                auto path = locate(node, output);
                outcome.located.push_back(Located{uint8_t(node), uint8_t(output), path ? content_of(*path) : ""});
            }
        return outcome;
    }
};

} // namespace

void nix_init()
{
    verbosity = lvlError;
    if (getEnv("KLAW_VERBOSE"))
        verbosity = lvlDebug;
    initLibStore(false);
    //VC: child processes must not inherit a preloaded mutant
    unsetenv("LD_PRELOAD");
    globalConfig.set("build-hook", "");
    globalConfig.set("sandbox", "false");
    globalConfig.set("build-users-group", "");
    globalConfig.set("substitute", "false");
    globalConfig.set("fsync-metadata", "false");
    globalConfig.set("max-jobs", "4");
    globalConfig.set("keep-build-log", "false");
}

rust::Vec<Outcome> replay(rust::Slice<const Node> graph, const Configuration & configuration, rust::Slice<const Step> steps)
{
    experimentalFeatureSettings.set(
        "experimental-features", "nix-command ca-derivations dynamic-derivations impure-derivations");
    globalConfig.set("keep-going", configuration.keep_going ? "true" : "false");
    if (!configuration.content_addressed_feature)
        experimentalFeatureSettings.set("experimental-features", "nix-command");
    Replay replay;
    replay.directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(replay.directory, true);
    replay.log_file = replay.directory / "build-log";
    writeFile(replay.log_file, "");
    replay.separate_evaluation_store = configuration.separate_evaluation_store;
    replay.open();
    for (size_t index = 0; index < graph.size(); ++index)
        replay.write_node(index, graph[index], configuration);
    rust::Vec<Outcome> outcomes;
    for (auto & step : steps) {
        replay.open();
        outcomes.push_back(replay.run(step));
    }
    return outcomes;
}
