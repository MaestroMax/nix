//VC: not klaw results. Small programs against a real local store, one per argument.
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/archive.hh"
#include "nix/util/file-system.hh"
#include "nix/util/signature/local-keys.hh"
#include <iostream>

using namespace nix;

static std::string as_archive(const std::string & text)
{
    StringSink sink;
    dumpString(text, sink);
    return sink.s;
}

//VC: hash of what is on disk now, next to the hash in the database
static void compare_hashes(Store & store, const StorePath & path)
{
    HashSink sink{HashAlgorithm::SHA256};
    store.narFromPath(path, sink);
    auto now = sink.finish().hash;
    auto known = store.queryPathInfo(path)->narHash;
    std::cout << "valid: " << store.isValidPath(path) << ", contents match the database: " << (now == known) << "\n";
}

int main(int argc, char ** argv)
{
    initLibStore(false);
    std::string which = argv[1];
    auto directory = createTempDir("/dev/shm", "nixcase");
    AutoDelete cleanup(directory, true);
    auto store = openStore("local?require-sigs=false&root=" + directory.string());
    StorePath missing("00000000000000000000000000000000-missing");

    if (which == "signature-of-unknown-path") {
        std::cout << "adding a signature to a path that is not valid" << std::endl;
        try {
            store->addSignatures(missing, {Signature{.keyName = "key", .sig = std::string(64, 'x')}});
        } catch (Error & error) {
            std::cout << "error: " << error.what() << "\n";
        }
    }

    if (which == "archive-with-extra-bytes") {
        auto archive = as_archive("hello");
        for (std::string extra : {std::string(), std::string("extra bytes")}) {
            StringSource source{archive + extra};
            try {
                auto path = store->addToStoreFromDump(
                    source, extra.empty() ? "plain" : "extra", FileSerialisationMethod::NixArchive,
                    ContentAddressMethod::Raw::NixArchive, HashAlgorithm::SHA256);
                std::cout << store->printStorePath(path) << " ";
                compare_hashes(*store, path);
            } catch (Error & error) {
                std::cout << "error: " << error.what() << "\n";
            }
        }
    }

    if (which == "failed-repair") {
        auto good = as_archive("good contents"), bad = as_archive("bad contents!");
        ValidPathInfo info{missing, UnkeyedValidPathInfo(*store, hashString(HashAlgorithm::SHA256, good))};
        info.narSize = good.size();
        StringSource first{good};
        store->addToStore(info, first, NoRepair, NoCheckSigs);
        std::cout << "before: ";
        compare_hashes(*store, missing);
        for (auto & archive : {bad, good.substr(0, 100)}) {
            StringSource second{archive};
            try {
                store->addToStore(info, second, Repair, NoCheckSigs);
            } catch (Error & error) {
                std::cout << "repair failed: " << error.what() << "\n";
            }
            try {
                std::cout << "after:  ";
                compare_hashes(*store, missing);
            } catch (Error & error) {
                std::cout << "error: " << error.what() << "\n";
            }
        }
    }

    if (which == "failed-add-then-retry") {
        auto archive = as_archive("contents");
        StorePath dependency("11111111111111111111111111111111-dependency");
        ValidPathInfo info{missing, UnkeyedValidPathInfo(*store, hashString(HashAlgorithm::SHA256, archive))};
        info.narSize = archive.size();
        ValidPathInfo dependency_info{dependency, info};
        info.references = {dependency};
        auto add = [&](const ValidPathInfo & what) {
            StringSource source{archive};
            try {
                store->addToStore(what, source, NoRepair, NoCheckSigs);
                std::cout << "added " << what.path.to_string() << "\n";
            } catch (Error & error) {
                std::cout << "error: " << error.what() << "\n";
            }
        };
        add(info);
        std::cout << "same store object says valid: " << store->isValidPath(missing) << "\n";
        add(dependency_info);
        add(info);
        auto fresh = openStore("local?root=" + directory.string());
        std::cout << "after a successful second try, a new store object says valid: " << fresh->isValidPath(missing) << "\n";
    }
}
