//VC: Model checks variable resolution in the real nix evaluator (ExprVar::bindVars, ExprWith::bindVars, EvalState::lookupVar).
//VC: usage: nixklaw scopes-wide | scopes-deep | scopes-audit | debugger-baseline | debugger-shadow | debugger-not-a-set | debugger-undefined | show SOURCE
mod language;
mod models;

#[cxx::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn evaluate(source: &str) -> Result<String>;
        fn debugger_view(source: &str, names: &str) -> String;
    }
}

fn main() {
    ffi::nix_init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mode = arguments.first().map_or("scopes-wide", String::as_str);
    let passed = match mode {
        "scopes-wide" => models::check_scopes(models::Alphabet::Wide, 3),
        "scopes-deep" => models::check_scopes(models::Alphabet::Deep, 5),
        "scopes-audit" => models::audit_scopes(),
        "debugger-baseline" => models::check_debugger(models::Stop::Break, false, true),
        "debugger-shadow" => models::check_debugger(models::Stop::Break, false, false),
        "debugger-not-a-set" => models::check_debugger(models::Stop::Break, true, true),
        "debugger-undefined" => models::check_debugger(models::Stop::UndefinedVariable, false, true),
        "show" => {
            println!("evaluate: {:?}", ffi::evaluate(&arguments[1]).map_err(|error| error.to_string()));
            println!("debugger: {}", ffi::debugger_view(&arguments[1], "a,b,true"));
            true
        }
        _ => panic!("unknown mode"),
    };
    std::process::exit(if passed { 0 } else { 1 });
}
