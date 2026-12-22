//VC: separate reproduction, not a klaw result: a registration that fails still leaves the path marked valid in the path-info cache
#include "nix/store/globals.hh"
#include "nix/store/local-store.hh"
#include "nix/store/store-open.hh"
#include "nix/util/file-system.hh"
#include <iostream>

using namespace nix;

int main()
{
    initLibStore(false);
    auto directory = createTempDir("/dev/shm", "nixklaw");
    AutoDelete cleanup(directory, true);
    auto store = openStore("local?root=" + directory.string());
    auto & local = dynamic_cast<LocalStore &>(*store);
    StorePath path{"00000000000000000000000000000000-user"}, missing{"11111111111111111111111111111111-missing"};
    ValidPathInfo info{path, UnkeyedValidPathInfo{*store, Hash{HashAlgorithm::SHA256}}};
    info.narSize = 1;
    info.references.insert(missing);
    try {
        local.registerValidPath(info);
        std::cout << "registration succeeded\n";
    } catch (InvalidPath & error) {
        std::cout << "registration refused: " << error.what() << "\n";
    }
    std::cout << "database says valid: " << local.isValidPathUncached(path) << "\n";
    std::cout << "isValidPath says:    " << store->isValidPath(path) << "\n";
}
