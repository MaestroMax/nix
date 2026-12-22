mod attribute_model;
mod formals_model;
mod indented_string_model;

#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn evaluate(source: &str, with_lines: bool) -> Result<String>;
        fn evaluate_isolated(source: &str, with_lines: bool) -> Result<String>;
    }
}

//VC: how a model treats the inputs that trigger the already confirmed bugs
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KnownBugs {
    //VC: compare them like everything else, in a forked child, and expect a counterexample
    Hunt,
    //VC: skip exactly the inputs that match the bug's trigger and check all the rest
    Skip,
    //VC: attributes only: search for a history where nix returns a wrong value instead of crashing
    FindWrongValue,
}

//VC: evaluate, optionally with attribute lines, optionally in a child process that may crash
pub fn run_nix(source: &str, with_lines: bool, isolated: bool) -> Result<String, String> {
    if isolated { ffi::evaluate_isolated(source, with_lines) } else { ffi::evaluate(source, with_lines) }.map_err(|error| error.what().to_string())
}

//VC: arguments are <attributes|strings|formals> <hunt|skip|find-wrong-value> <depth> [oracle mutation name]
fn main() {
    ffi::nix_init();
    let arguments: Vec<String> = std::env::args().collect();
    let argument = |index: usize, default: &str| arguments.get(index).cloned().unwrap_or(default.to_string());
    let known_bugs = match argument(2, "skip").as_str() {
        "hunt" => KnownBugs::Hunt,
        "skip" => KnownBugs::Skip,
        "find-wrong-value" => KnownBugs::FindWrongValue,
        other => panic!("unknown mode {other}"),
    };
    let depth: usize = argument(3, "4").parse().expect("depth");
    let mutation = argument(4, "none");
    let started = std::time::Instant::now();
    match argument(1, "attributes").as_str() {
        "attributes" => attribute_model::run(known_bugs, depth, &mutation),
        "strings" => indented_string_model::run(known_bugs, depth, &mutation),
        "formals" => formals_model::run(depth, &mutation),
        other => panic!("unknown model {other}"),
    }
    println!("elapsed {:.1} s", started.elapsed().as_secs_f64());
}
