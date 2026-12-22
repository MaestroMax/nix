//VC: Compile the shim against the real nix headers and link the real nix libraries.
//VC: NIX_MUTANT_INCLUDE (optional) is a directory searched BEFORE nix's headers, so a
//VC: mutated copy of a header at <dir>/nix/expr/foo.hh shadows the real one (negative control).
const NIX_LIBRARIES: [&str; 3] = ["nix-store", "nix-util", "sqlite3"];

//VC: build script entry point
fn main() {
    let mut build = cxx_build::bridge("src/main.rs");
    build.file("src/shim.cc").include("src").std("c++23").flag("-O1").flag("-g").flag("-w");
    if let Ok(dir) = std::env::var("NIX_MUTANT_INCLUDE") {
        if !dir.is_empty() {
            //VC: cargo walks this directory, so editing a mutant forces a rebuild
            println!("cargo:rerun-if-changed={}", dir);
            build.include(dir);
        }
    }
    for library in NIX_LIBRARIES {
        let found = pkg_config::Config::new().cargo_metadata(false).probe(library).unwrap();
        for path in &found.include_paths {
            build.include(path);
        }
        for path in &found.link_paths {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", path.display());
        }
    }
    build.compile("nixklaw_shim");
    //VC: emitted after the shim, because the linker resolves left to right under --as-needed
    for library in NIX_LIBRARIES {
        pkg_config::Config::new().probe(library).unwrap();
    }
    //VC: the shim replaces some sqlite functions, so the program must export them to the nix libraries
    println!("cargo:rustc-link-arg=-rdynamic");
    println!("cargo:rustc-link-arg=-ldl");
    println!("cargo:rerun-if-changed=src/shim.cc");
    println!("cargo:rerun-if-changed=src/shim.hh");
    println!("cargo:rerun-if-env-changed=NIX_MUTANT_INCLUDE");
}
