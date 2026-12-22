#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "nix/store/derivations.hh"
#include "nix/store/derivation/aterm.hh"
#include "nix/store/derivation/resolution.hh"
#include "nix/store/downstream-placeholder.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-api.hh"
#include "nix/store/store-open.hh"
#include "nix/util/config-global.hh"
#include "nix/util/logging.hh"
#include <nlohmann/json.hpp>

using namespace nix;

static std::shared_ptr<Store> store;
static std::vector<SingleDerivedPath> possible_inputs;

void nix_init()
{
    verbosity = lvlError;
    initLibStore(false);
    experimentalFeatureSettings.set("experimental-features", "ca-derivations dynamic-derivations");
    store = openStore("dummy://").get_ptr();
    auto first = makeConstantStorePathRef(StorePath{"g1w7hy3qg1w7hy3qg1w7hy3qg1w7hy3q-first.drv"});
    auto second = makeConstantStorePathRef(StorePath{"g1w7hy3qg1w7hy3qg1w7hy3qg1w7hy3r-first.drv"});
    auto built = [](ref<const SingleDerivedPath> path, std::string output) {
        return SingleDerivedPath{SingleDerivedPath::Built{path, output}};
    };
    //VC: 0 first^out, 1 first^dev, 2 second^out (same name), 3 first^out^out, 4 first^out^out^out
    possible_inputs.push_back(built(first, "out"));
    possible_inputs.push_back(built(first, "dev"));
    possible_inputs.push_back(built(second, "out"));
    possible_inputs.push_back(built(make_ref<const SingleDerivedPath>(possible_inputs[0]), "out"));
    possible_inputs.push_back(built(make_ref<const SingleDerivedPath>(possible_inputs[3]), "out"));
}

rust::String placeholder(uint8_t input)
{
    if (input == 5)
        return hashPlaceholder("out");
    return DownstreamPlaceholder::fromSingleDerivedPathBuilt(std::get<SingleDerivedPath::Built>(possible_inputs[input].raw()))
        .render();
}

static Derivation make(const Description & description)
{
    Derivation derivation{
        .platform = "x86_64-linux", .builder = std::string(description.builder), .name = "resolve-me"};
    derivation.args = {"-c", std::string(description.argument)};
    derivation.env.emplace("value", std::string(description.environment_value));
    derivation.env.emplace(std::string(description.environment_name) + "NAME", "constant");
    if (!description.json.empty())
        derivation.structuredAttrs = StructuredAttrs::parse(std::string(description.json));
    switch (description.kind) {
    case 0:
        derivation.outputs.insert_or_assign("out", DerivationOutput::Deferred{});
        derivation.outputs.insert_or_assign("dev", DerivationOutput::Deferred{});
        derivation.env["out"] = derivation.env["dev"] = "";
        break;
    case 1: {
        ContentAddress address{ContentAddressMethod::Raw::Flat, hashString(HashAlgorithm::SHA256, "fixed")};
        derivation.outputs.insert_or_assign("out", DerivationOutput::CAFixed{address});
        derivation.env["out"] =
            store->printStorePath(DerivationOutput::CAFixed{address}.path(*store, derivation.name, "out"));
        break;
    }
    default:
        derivation.outputs.insert_or_assign(
            "out", DerivationOutput::CAFloating{ContentAddressMethod::Raw::NixArchive, HashAlgorithm::SHA256});
        derivation.env["out"] = hashPlaceholder("out");
    }
    return derivation;
}

static Rendered render(const Derivation & derivation)
{
    Rendered rendered;
    rendered.present = true;
    rendered.text = unparse(derivation, *store);
    if (derivation.structuredAttrs)
        rendered.text = std::string(rendered.text) + "\n" + nlohmann::json(derivation.structuredAttrs->structuredAttrs).dump();
    for (auto & [name, output] : derivation.outputs)
        rendered.has_deferred_output |= std::holds_alternative<DerivationOutput::Deferred>(output.raw);
    return rendered;
}

static std::optional<BasicDerivation> attempt(const Description & description, rust::Slice<const Mapping> mapping)
{
    auto derivation = make(description);
    derivation.inputs.insert(SingleDerivedPath::Opaque{StorePath{"g1w7hy3qg1w7hy3qg1w7hy3qg1w7hy3q-source"}});
    for (int input = 0; input < 5; ++input)
        if (description.inputs & (1 << input))
            derivation.inputs.insert(possible_inputs[input]);
    return tryResolve(
        derivation,
        *store,
        [&](ref<const SingleDerivedPath> path, const std::string & output) -> std::optional<StorePath> {
            SingleDerivedPath asked{SingleDerivedPath::Built{path, output}};
            for (auto & entry : mapping)
                if (possible_inputs[entry.input] == asked)
                    return store->parseStorePath(std::string(entry.path));
            return std::nullopt;
        });
}

Rendered resolve(const Description & description, rust::Slice<const Mapping> mapping)
{
    auto resolved = attempt(description, mapping);
    return resolved ? render(unresolve(*resolved)) : Rendered{};
}

Rendered resolve_twice(const Description & description, rust::Slice<const Mapping> mapping)
{
    auto resolved = attempt(description, mapping);
    if (!resolved)
        return Rendered{};
    bool asked = false;
    auto again = tryResolve(
        unresolve(*resolved), *store, [&](ref<const SingleDerivedPath>, const std::string &) -> std::optional<StorePath> {
            asked = true;
            return std::nullopt;
        });
    if (asked || !again)
        return Rendered{};
    return render(unresolve(*again));
}

Rendered instantiate(const Description & description, rust::Slice<const rust::String> sources)
{
    auto derivation = make(description);
    for (auto & source : sources)
        derivation.inputs.insert(SingleDerivedPath::Opaque{store->parseStorePath(std::string(source))});
    fillInOutputPaths(derivation, *store);
    return render(derivation);
}
