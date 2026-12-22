#[cxx::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn evaluate(source: &str) -> Result<String>;
    }
}

fn main() {
    ffi::nix_init();
    for source in ["let x = 1; in { a = x; } // { b = [ x 2 ]; }", "with { x = 1; }; let x = 2; in x", "{ }.a", "let a = a; in a", "if true then 1 else 2"] {
        println!("{source}  =>  {:?}", ffi::evaluate(source).map_err(|e| e.to_string()));
    }
}
