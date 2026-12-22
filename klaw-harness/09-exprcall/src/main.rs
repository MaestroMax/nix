mod capture;
mod language;
mod laziness;
mod lifecycle;

#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn reset_evaluator();
        fn force_twice(source: &str) -> String;
        fn force_deeply(source: &str) -> String;
        fn force_graph(steps: &[u8]) -> String;
    }
}

use std::cell::Cell;

thread_local! { static EVALUATIONS: Cell<usize> = const { Cell::new(0) }; }

//VC: count evaluations and renew the evaluator now and then, because parsed expressions are never freed
pub fn count_evaluation() {
    EVALUATIONS.with(|count| {
        count.set(count.get() + 1);
        if count.get() % 20_000 == 0 {
            ffi::reset_evaluator();
        }
    });
}

//VC: run the named models (all of them by default)
fn main() {
    ffi::nix_init();
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let selected = |name: &str| wanted.is_empty() || wanted.iter().any(|each| each == name);
    let mut passed = true;
    for (name, run) in [
        ("lifecycle", lifecycle::check as fn() -> bool),
        ("capture", capture::check),
        ("laziness", laziness::check),
    ] {
        if selected(name) {
            let start = std::time::Instant::now();
            let before = EVALUATIONS.with(|count| count.get());
            passed &= run();
            println!("== {name}: {} real evaluations, {:?}\n", EVALUATIONS.with(|count| count.get()) - before, start.elapsed());
        }
    }
    std::process::exit(if passed { 0 } else { 1 });
}
