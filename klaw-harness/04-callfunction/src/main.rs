#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init(names_to_intern: &[&str]);
        fn call_in_groups(callee: &str, arguments: &[&str], group_sizes: &[usize]) -> String;
        fn call_delayed(callee: &str, arguments: &[&str]) -> String;
        fn call_shared_prefix(callee: &str, prefix: &[&str], first: &[&str], second: &[&str]) -> Vec<String>;
        fn call_depth_is_balanced() -> bool;
    }
}
mod formals;
mod grouping;

use formals::{Expected, FormalShape, FormalsCall, Passed};
use grouping::{Application, Term};
use std::time::Instant;

//VC: print the verdict of one checked model; returns false when a rule broke or a goal was not reached
macro_rules! report {
    ($title:expr, $checker:expr) => {{
        let started = Instant::now();
        println!("== {}", $title);
        match $checker.check() {
            Ok(coverage) => {
                println!("   PASS {:?} in {:.1?}", coverage.stats, started.elapsed());
                for witness in &coverage.witnesses {
                    println!("   cover {:<55} depth {}", witness.name, witness.path.events.len());
                }
                true
            }
            Err(error) => {
                println!("   FAIL {error}\n   after {:.1?}", started.elapsed());
                false
            }
        }
    }};
}

fn check_formals() -> bool {
    let bound = |state: &FormalsCall| matches!(state.expected(), Expected::Bound(_));
    report!(
        "formals matching",
        klaw::checker(FormalsCall::empty())
            .cover("missing and unexpected at once", |state, _| !state.missing().is_empty() && !state.unexpected().is_empty())
            .cover("two unexpected arguments", |state, _| state.unexpected().len() == 2)
            .cover("ellipsis accepts an extra argument", move |state, _| bound(state) && state.ellipsis && state.passed[3] == Passed::Number)
            .cover("default refers to a later formal", move |state, _| {
                bound(state)
                    && state.formals[0] == FormalShape::DefaultVariable(2)
                    && state.formals[2] == FormalShape::DefaultVariable(1)
                    && state.formals[1] == FormalShape::Required
                    && state.passed[0] == Passed::Missing
                    && state.passed[2] == Passed::Missing
            })
            .cover("three defaults form a cycle", |state, _| {
                state.formals == [FormalShape::DefaultVariable(1), FormalShape::DefaultVariable(2), FormalShape::DefaultVariable(0)]
            })
            .cover("default reads the @-binding", move |state, _| {
                bound(state)
                    && state.whole_named
                    && state.ellipsis
                    && state.formals[1] == FormalShape::DefaultFromWhole(3)
                    && state.passed[3] == Passed::Number
                    && state.passed[1] == Passed::Missing
            })
            .cover("full layered argument", move |state, _| {
                bound(state) && state.form == formals::ArgumentForm::Layered && !state.passed.contains(&Passed::Missing)
            })
            .cover("argument is not a set", |state, _| state.form == formals::ArgumentForm::NotASet)
    )
}

fn check_grouping() -> bool {
    use Term::*;
    let callees: Vec<Term> = vec![
        Number(5),
        Throws,
        PlainSet,
        Identity,
        Curried(1),
        Curried(2),
        Curried(3),
        Gather(1),
        Gather(2),
        Gather(3),
        Last(1),
        Last(2),
        Pattern,
        Term::functor(Curried(2)),
        Term::functor(Gather(1)),
        Term::functor(Gather(2)),
        Term::functor(Gather(3)),
        Term::functor(Last(1)),
        Term::functor(Last(2)),
        Term::functor(Pattern),
        Term::functor(Term::applied(Gather(3), Number(6))),
        Term::functor(Term::functor(Gather(3))),
        Term::functor(Term::functor(Last(3))),
        Term::functor(Number(5)),
        Term::functor(Throws),
        Term::applied(Gather(3), Number(6)),
        Term::applied(Last(3), Number(6)),
    ];
    let arguments: Vec<Term> =
        vec![Throws, Identity, Curried(2), Gather(2), Last(2), PlainSet, Pattern, Term::functor(Gather(3)), Term::applied(Last(2), Number(7))];
    let not_callable = "error: attempt to call something which is not a function";
    report!(
        "groupings of mixed callables",
        klaw::checker(Application {
            callees: Box::leak(callees.into_boxed_slice()),
            argument_choices: Box::leak(arguments.into_boxed_slice()),
            maximum_arguments: 6,
            maximum_special_arguments: 3,
            callee: None,
            arguments: Vec::new(),
        })
        .cover("over-applied primop reaches a functor", |state, _| {
            state.callee == Some(Last(2)) && state.arguments.len() == 4 && matches!(state.arguments[1], Functor(_)) && state.succeeds()
        })
        .cover("functor returns a partly applied primop", |state, _| {
            state.callee == Some(Term::functor(Gather(3))) && state.arguments.len() == 1 && state.result() == "<function>"
        })
        .cover("nested functor completes", |state, _| {
            state.callee == Some(Term::functor(Term::functor(Gather(3)))) && state.arguments.len() == 1 && state.succeeds()
        })
        .cover("lambda result called as a pattern function", |state, _| {
            state.callee == Some(Identity) && state.arguments == [Pattern, PlainSet, Number(3)]
        })
        .cover("calling data after a full call", move |state, _| {
            state.arguments.len() == 3 && state.callee == Some(Gather(2)) && state.failure().starts_with(not_callable)
        })
        .cover("set pattern rejects a non-set late", |state, _| {
            state.arguments.len() == 2 && state.failure().starts_with("error: expected a set")
        })
    )
}

fn check_long_calls() -> bool {
    use Term::*;
    let mut callees = Vec::new();
    for arity in 1..=8 {
        callees.extend([Gather(arity), Last(arity), Curried(arity), Term::functor(Gather(arity)), Term::functor(Last(arity))]);
        if arity > 1 {
            callees.extend([Term::applied(Gather(arity), Number(6)), Term::functor(Term::applied(Last(arity), Number(6)))]);
        }
    }
    report!(
        "groupings of primops up to the arity limit",
        klaw::checker(Application {
            callees: Box::leak(callees.into_boxed_slice()),
            argument_choices: Box::leak(vec![Last(8), Curried(1)].into_boxed_slice()),
            maximum_arguments: 9,
            maximum_special_arguments: 1,
            callee: None,
            arguments: Vec::new(),
        })
        .cover("eight arguments fill the buffer", |state, _| {
            state.callee == Some(Gather(8)) && state.arguments.len() == 8 && state.result().starts_with('[')
        })
        .cover("arity 8 over-applied into another primop", |state, _| {
            state.callee == Some(Last(8)) && state.arguments.len() == 9 && state.succeeds()
        })
        .cover("functor plus seven arguments fill the buffer", |state, _| {
            state.callee == Some(Term::functor(Gather(8))) && state.arguments.len() == 7 && state.result().starts_with('[')
        })
    )
}

fn main() {
    //VC: symbol numbers decide the order of formals inside nix, so the order is an input: try NAME_ORDER="d whole c b a"
    let order = std::env::var("NAME_ORDER").unwrap_or_else(|_| "c whole a d b".into());
    let names: Vec<&str> = order.split_whitespace().collect();
    println!("symbol order {names:?}");
    ffi::nix_init(&names);
    let only = std::env::var("ONLY").unwrap_or_default();
    let models: [(&str, fn() -> bool); 3] = [("formals", check_formals), ("grouping", check_grouping), ("long", check_long_calls)];
    let mut all_passed = true;
    for (name, check) in models {
        if only.is_empty() || only == name {
            all_passed &= check();
        }
    }
    let balanced = ffi::call_depth_is_balanced();
    println!("== call depth returned to zero after all calls: {balanced}");
    if !(all_passed && balanced) {
        std::process::exit(1);
    }
}
