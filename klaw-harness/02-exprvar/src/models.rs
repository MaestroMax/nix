use crate::ffi;
use crate::language::{Binding, Expression, Failure, Name, Scope, evaluate, print, statically_undefined};
use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeSet;
use std::rc::Rc;

//VC: far above the depth of any terminating program in the model
const FUEL: u32 = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Alphabet {
    //VC: every construct
    Wide,
    //VC: the constructs that change level, fromWith or prevWith, nested deeper
    Deep,
    //VC: for the debugger model
    Debugger { with_not_a_set: bool },
}

//VC: one construct wrapped around the hole; the first field is the bound name, "other" means the other of a and b
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wrap {
    LetValue(Name),
    LetAlias(Name),
    LetOther(Name),
    LetSetWithOther(Name),
    LetInherit(Name),
    LetInheritFromSibling(Name),
    LetInheritFromInherited(Name),
    RecBody(Name),
    RecDynamicBody(Name),
    PlainSetBody(Name),
    WithValue(Name),
    WithOther(Name),
    WithInherit(Name),
    WithVariable(Name),
    WithRec(Name),
    LambdaValue(Name),
    LambdaOther(Name),
    FormalsSiblingDefault(Name),
    FormalsWholeArgument(Name),
    FormalsDefaultBody(Name),
    LetThunkBody(Name),
    LetInheritSourceBody(Name),
    SetInheritSourceBody(Name),
    WithHeadBody(Name),
    MergedSetBody(Name),
    //VC: `let x = with x; other; in ..`: the `with` subject needs itself
    LetWithItself(Name),
    //VC: `let a = b; b = a; in ..`
    LetCycle,
    WithThrow,
    WithEmpty,
    WithInteger,
    //VC: `with { x = ..; forced = 0; }`, so that a probe can force it before the debugger stops
    WithForceable(Name),
}

const NAME_WRAPS: [fn(Name) -> Wrap; 26] = [
    Wrap::LetValue,
    Wrap::LetAlias,
    Wrap::LetOther,
    Wrap::LetSetWithOther,
    Wrap::LetInherit,
    Wrap::LetInheritFromSibling,
    Wrap::LetInheritFromInherited,
    Wrap::RecBody,
    Wrap::RecDynamicBody,
    Wrap::PlainSetBody,
    Wrap::WithValue,
    Wrap::WithOther,
    Wrap::WithInherit,
    Wrap::WithVariable,
    Wrap::WithRec,
    Wrap::LambdaValue,
    Wrap::LambdaOther,
    Wrap::FormalsSiblingDefault,
    Wrap::FormalsWholeArgument,
    Wrap::FormalsDefaultBody,
    Wrap::LetThunkBody,
    Wrap::LetInheritSourceBody,
    Wrap::SetInheritSourceBody,
    Wrap::WithHeadBody,
    Wrap::MergedSetBody,
    Wrap::LetWithItself,
];

impl Alphabet {
    fn wraps(self) -> Vec<Wrap> {
        let both = |constructors: &[fn(Name) -> Wrap]| -> Vec<Wrap> { constructors.iter().flat_map(|wrap| [wrap(Name::A), wrap(Name::B)]).collect() };
        match self {
            Alphabet::Wide => {
                let mut wraps = both(&NAME_WRAPS);
                wraps.extend([Wrap::LetValue(Name::True), Wrap::WithValue(Name::True), Wrap::LetCycle, Wrap::WithThrow, Wrap::WithEmpty, Wrap::WithInteger]);
                wraps
            }
            Alphabet::Deep => {
                let mut wraps = both(&[Wrap::LetValue, Wrap::LetOther, Wrap::WithValue, Wrap::WithOther, Wrap::RecDynamicBody]);
                wraps.extend([Wrap::WithEmpty, Wrap::SetInheritSourceBody(Name::A)]);
                wraps
            }
            Alphabet::Debugger { with_not_a_set } => {
                let mut wraps = both(&[Wrap::LetValue, Wrap::LambdaValue, Wrap::SetInheritSourceBody, Wrap::WithForceable]);
                if with_not_a_set {
                    wraps.push(Wrap::WithInteger);
                }
                wraps
            }
        }
    }
}

//VC: the other of the two names
fn other(name: Name) -> Name {
    if name == Name::A { Name::B } else { Name::A }
}

//VC: build the program of `wraps`, innermost expression `hole`
fn program(wraps: &[Wrap], hole: Expression) -> Rc<Expression> {
    let mut body = Rc::new(hole);
    for (depth, wrap) in wraps.iter().enumerate().rev() {
        //VC: unique per binding, so a printed number says which definition was found
        let value = |which: i64| Rc::new(Expression::Integer(10 * (depth as i64 + 1) + which));
        let variable = |name: Name| Rc::new(Expression::Variable(name));
        let set = |bindings: Vec<Binding>| Rc::new(Expression::Set { recursive: false, bindings: Rc::new(bindings) });
        let rec_set = |bindings: Vec<Binding>| Rc::new(Expression::Set { recursive: true, bindings: Rc::new(bindings) });
        let let_in = |bindings: Vec<Binding>, body: Rc<Expression>| Expression::Let { bindings: Rc::new(bindings), body };
        let result = Name::Result(depth as u8);
        let inner = body.clone();
        body = Rc::new(match *wrap {
            Wrap::LetValue(name) => let_in(vec![Binding::Plain(name, value(1))], inner),
            Wrap::LetAlias(name) => let_in(vec![Binding::Plain(name, value(1)), Binding::Plain(other(name), variable(name))], inner),
            Wrap::LetOther(name) => let_in(vec![Binding::Plain(name, variable(other(name)))], inner),
            Wrap::LetSetWithOther(name) => let_in(vec![Binding::Plain(name, set(vec![Binding::Plain(other(name), value(1))]))], inner),
            Wrap::LetInherit(name) => let_in(vec![Binding::Inherit(name), Binding::Plain(other(name), value(1))], inner),
            Wrap::LetInheritFromSibling(name) => let_in(
                vec![Binding::InheritFrom(variable(other(name)), name), Binding::Plain(other(name), set(vec![Binding::Plain(name, value(1))]))],
                inner,
            ),
            Wrap::LetInheritFromInherited(name) => {
                let_in(vec![Binding::Inherit(other(name)), Binding::InheritFrom(variable(other(name)), name)], inner)
            }
            Wrap::RecBody(name) => Expression::Select {
                set: rec_set(vec![Binding::Plain(name, value(1)), Binding::Plain(other(name), variable(name)), Binding::Plain(result, inner)]),
                name: result,
            },
            Wrap::RecDynamicBody(name) => {
                Expression::Select { set: rec_set(vec![Binding::Plain(name, value(1)), Binding::Dynamic(result, inner)]), name: result }
            }
            Wrap::PlainSetBody(name) => {
                Expression::Select { set: set(vec![Binding::Plain(name, value(1)), Binding::Plain(result, inner)]), name: result }
            }
            Wrap::WithValue(name) => Expression::With { head: set(vec![Binding::Plain(name, value(1))]), body: inner },
            Wrap::WithOther(name) => Expression::With { head: set(vec![Binding::Plain(name, variable(other(name)))]), body: inner },
            Wrap::WithInherit(name) => {
                Expression::With { head: set(vec![Binding::Inherit(name), Binding::Plain(other(name), value(1))]), body: inner }
            }
            Wrap::WithVariable(name) => Expression::With { head: variable(name), body: inner },
            Wrap::WithRec(name) => Expression::With {
                head: rec_set(vec![Binding::Plain(name, variable(other(name))), Binding::Plain(other(name), value(1))]),
                body: inner,
            },
            Wrap::LambdaValue(name) => Expression::CallSimple { parameter: name, body: inner, argument: value(1) },
            Wrap::LambdaOther(name) => Expression::CallSimple { parameter: name, body: inner, argument: variable(other(name)) },
            Wrap::FormalsSiblingDefault(name) => Expression::CallFormals {
                formals: Rc::new(vec![(name, None), (other(name), Some(variable(name)))]),
                whole: None,
                body: inner,
                argument: set(vec![Binding::Plain(name, value(1))]),
            },
            Wrap::FormalsWholeArgument(name) => Expression::CallFormals {
                formals: Rc::new(vec![(name, Some(variable(other(name))))]),
                whole: Some(other(name)),
                body: inner,
                argument: set(vec![]),
            },
            Wrap::FormalsDefaultBody(name) => Expression::CallFormals {
                formals: Rc::new(vec![(name, Some(value(1))), (result, Some(inner))]),
                whole: None,
                body: variable(result),
                argument: set(vec![]),
            },
            Wrap::LetThunkBody(name) => let_in(vec![Binding::Plain(name, value(1)), Binding::Plain(result, inner)], variable(result)),
            Wrap::LetInheritSourceBody(name) => let_in(
                vec![Binding::Plain(name, value(1)), Binding::InheritFrom(set(vec![Binding::Plain(result, inner)]), result)],
                variable(result),
            ),
            Wrap::SetInheritSourceBody(name) => Expression::Select {
                set: set(vec![Binding::Plain(name, value(1)), Binding::InheritFrom(set(vec![Binding::Plain(result, inner)]), result)]),
                name: result,
            },
            Wrap::WithHeadBody(name) => {
                Expression::With { head: set(vec![Binding::Plain(name, value(1)), Binding::Plain(result, inner)]), body: variable(result) }
            }
            Wrap::MergedSetBody(name) => Expression::Select {
                set: Rc::new(Expression::SplitSet {
                    first: 1,
                    bindings: Rc::new(vec![
                        Binding::InheritFrom(set(vec![Binding::Plain(name, value(1))]), name),
                        Binding::InheritFrom(set(vec![Binding::Plain(result, inner)]), result),
                    ]),
                }),
                name: result,
            },
            Wrap::LetWithItself(name) => {
                let_in(vec![Binding::Plain(name, Rc::new(Expression::With { head: variable(name), body: variable(other(name)) }))], inner)
            }
            Wrap::LetCycle => {
                let_in(vec![Binding::Plain(Name::A, variable(Name::B)), Binding::Plain(Name::B, variable(Name::A))], inner)
            }
            Wrap::WithThrow => Expression::With { head: Rc::new(Expression::Throw), body: inner },
            Wrap::WithEmpty => Expression::With { head: set(vec![]), body: inner },
            Wrap::WithInteger => Expression::With { head: value(1), body: inner },
            Wrap::WithForceable(name) => Expression::With {
                head: set(vec![Binding::Plain(name, value(1)), Binding::Plain(Name::Forced, value(2))]),
                body: inner,
            },
        });
    }
    body
}

//VC: what the manual says a program does
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    //VC: rejected before evaluation because of any one of these names
    StaticallyUndefined(BTreeSet<Name>),
    Prints(String),
    Fails(Failure),
}

//VC: run the oracle
fn expected(source: &Rc<Expression>) -> Outcome {
    let mut undefined = BTreeSet::new();
    statically_undefined(source, &BTreeSet::from([Name::True]), false, &mut undefined);
    if !undefined.is_empty() {
        return Outcome::StaticallyUndefined(undefined);
    }
    match evaluate(source, &Scope::global(), FUEL).and_then(|value| print(value, FUEL)) {
        Ok(text) => Outcome::Prints(text),
        Err(failure) => Outcome::Fails(failure),
    }
}

//VC: does the real evaluator's answer say the same as the oracle?
fn agrees(expected: &Outcome, actual: &Result<String, String>) -> bool {
    match (expected, actual) {
        (Outcome::Prints(expected), Ok(actual)) => expected == actual,
        (Outcome::StaticallyUndefined(names), Err(message)) => names.iter().any(|name| *message == format!("undefined variable '{}'", name.text())),
        (Outcome::Fails(failure), Err(message)) => match failure {
            Failure::Undefined(name) => *message == format!("undefined variable '{}'", name.text()),
            Failure::MissingAttribute(name) => *message == format!("attribute '{}' missing", name.text()),
            Failure::Boom => message == "boom",
            Failure::InfiniteRecursion => message == "infinite recursion encountered",
            Failure::NotASet => message.starts_with("expected a set but found "),
        },
        _ => false,
    }
}

//VC: state: the constructs entered so far, outermost first
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct NestedScopes {
    wraps: Vec<Wrap>,
    alphabet: Alphabet,
    maximum: usize,
}

const PROBES: [Name; 3] = [Name::A, Name::B, Name::True];

impl Machine for NestedScopes {
    type Event = Wrap;
    type Output = ();

    fn step(&mut self, wrap: Wrap, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.wraps.len() == self.maximum {
            return Err(Disabled);
        }
        self.wraps.push(wrap);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        for name in PROBES {
            let source = program(&self.wraps, Expression::Variable(name));
            let expected = expected(&source);
            let actual = ffi::evaluate(&source.text()).map_err(|error| error.to_string());
            if !agrees(&expected, &actual) {
                println!("DISAGREE\n  source:   {}\n  expected: {expected:?}\n  actual:   {actual:?}", source.text());
                return Err(match (&expected, &actual) {
                    (Outcome::StaticallyUndefined(_) | Outcome::Fails(Failure::Undefined(_)), _) => "UndefinedVariableIsReported",
                    (Outcome::Prints(_), _) => "VariableHasTheDefinitionTheManualSays",
                    _ => "FailureIsTheOneTheManualImplies",
                });
            }
        }
        Ok(())
    }
}

impl Explore for NestedScopes {
    fn events(&self, out: &mut Vec<Wrap>) {
        if self.wraps.len() < self.maximum {
            out.extend(self.alphabet.wraps());
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: small instance that also checks the model itself: repeated steps and rules must agree, unequal states must not collide
pub fn audit_scopes() -> bool {
    match klaw::checker(NestedScopes { wraps: vec![], alphabet: Alphabet::Wide, maximum: 2 }).audit().check() {
        Ok(stats) => {
            println!("PASS audit {stats:?}");
            true
        }
        Err(error) => {
            println!("FAIL audit {error}");
            false
        }
    }
}

//VC: for coverage goals: the oracle's answer for a probe of `a`
fn answer_for_a(state: &NestedScopes) -> Outcome {
    expected(&program(&state.wraps, Expression::Variable(Name::A)))
}

//VC: is this one of the simple `with` constructs?
fn is_with(wrap: &Wrap) -> bool {
    matches!(wrap, Wrap::WithValue(_) | Wrap::WithOther(_) | Wrap::WithEmpty)
}

pub fn check_scopes(alphabet: Alphabet, maximum: usize) -> bool {
    let started = std::time::Instant::now();
    let mut checker = klaw::checker(NestedScopes { wraps: vec![], alphabet, maximum })
        .cover("a `with` inside a lexical definition does not shadow it", |state, _| {
            state.wraps[..] == [Wrap::LetValue(Name::A), Wrap::WithValue(Name::A)] && answer_for_a(state) == Outcome::Prints("11".into())
        })
        .cover("inner `with` misses, outer `with` two levels up answers (prevWith > 1)", |state, _| {
            matches!(state.wraps[..], [Wrap::WithValue(Name::A), Wrap::LetValue(Name::B), Wrap::WithEmpty])
                && answer_for_a(state) == Outcome::Prints("11".into())
        })
        .cover("every enclosing `with` misses, undefined at run time", |state, _| {
            state.wraps.iter().filter(|wrap| is_with(wrap)).count() == 2 && answer_for_a(state) == Outcome::Fails(Failure::Undefined(Name::A))
        })
        .cover("statically undefined", |state, _| {
            !state.wraps.is_empty() && matches!(answer_for_a(state), Outcome::StaticallyUndefined(names) if names.contains(&Name::A))
        })
        .cover("a definition found through the environment of `inherit (from)`", |state, _| {
            matches!(state.wraps[..], [Wrap::LetValue(Name::A), Wrap::SetInheritSourceBody(_)]) && answer_for_a(state) == Outcome::Prints("11".into())
        });
    if alphabet == Alphabet::Wide {
        checker = checker
            .cover("infinite recursion", |state, _| answer_for_a(state) == Outcome::Fails(Failure::InfiniteRecursion))
            .cover("the `with` set itself throws", |state, _| answer_for_a(state) == Outcome::Fails(Failure::Boom))
            .cover("a throwing `with` is never forced for a lexical definition", |state, _| {
                state.wraps[..] == [Wrap::LetValue(Name::A), Wrap::WithThrow] && answer_for_a(state) == Outcome::Prints("11".into())
            })
            .cover("the `with` subject is not a set", |state, _| answer_for_a(state) == Outcome::Fails(Failure::NotASet))
            .cover("the found definition is itself a set", |state, _| {
                matches!(answer_for_a(state), Outcome::Prints(text) if text.starts_with('{') && text.len() > 3)
            })
            .cover("a built-in name beats `with`", |state, _| state.wraps[..] == [Wrap::WithValue(Name::True)])
            .cover("a `let` beats a built-in name", |state, _| state.wraps[..] == [Wrap::LetValue(Name::True)]);
    }
    report(checker.check(), started)
}

//VC: print verdict, bounds and witnesses
fn report<M: Machine + Explore + std::fmt::Debug>(outcome: Result<klaw::Coverage<klaw::Trace<M>>, klaw::Error<M>>, started: std::time::Instant) -> bool
where
    klaw::Error<M>: std::fmt::Display,
{
    match outcome {
        Ok(coverage) => {
            println!("PASS {:?} in {:.1?}", coverage.stats, started.elapsed());
            for witness in &coverage.witnesses {
                println!("  covered: {} by {:?}", witness.name, witness.path.events);
            }
            true
        }
        Err(error) => {
            println!("FAIL rule {:?} in {:.1?}\n{error}", error.rule(), started.elapsed());
            false
        }
    }
}

//VC: how the innermost expression stops in the debugger
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stop {
    //VC: `builtins.break`, once with every `with` still lazy and once after forcing them
    Break,
    //VC: a name nobody defines, below at least one `with`, which reaches lookupVar's own error
    UndefinedVariable,
}

//VC: state as in NestedScopes; compares what the debugger shows for a name with what the name means there
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DebuggerScopes {
    wraps: Vec<Wrap>,
    stop: Stop,
    with_not_a_set: bool,
    //VC: named assumption: leave out names that have both a lexical and a `with` definition, to see past that finding
    skip_shadowed_names: bool,
    maximum: usize,
}

impl DebuggerScopes {
    //VC: the program text around a literal hole
    fn source(&self, hole: &str) -> String {
        const PLACEHOLDER: i64 = 987654321;
        program(&self.wraps, Expression::Integer(PLACEHOLDER)).text().replace(&PLACEHOLDER.to_string(), hole)
    }
    //VC: what the scoping rules give for a name at the stop
    fn meaning(&self, name: Name) -> Outcome {
        expected(&program(&self.wraps, Expression::Variable(name)))
    }
}

impl Machine for DebuggerScopes {
    type Event = Wrap;
    type Output = ();

    fn step(&mut self, wrap: Wrap, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.wraps.len() == self.maximum {
            return Err(Disabled);
        }
        self.wraps.push(wrap);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let has_with = self.wraps.iter().any(|wrap| matches!(wrap, Wrap::WithForceable(_) | Wrap::WithInteger));
        let innermost_with_is_a_set =
            self.wraps.iter().rev().find(|wrap| matches!(wrap, Wrap::WithForceable(_) | Wrap::WithInteger)).is_some_and(|wrap| *wrap != Wrap::WithInteger);
        let holes: Vec<&str> = match self.stop {
            Stop::Break if innermost_with_is_a_set => vec!["builtins.break 0", "builtins.seq forced (builtins.break 0)"],
            Stop::Break => vec!["builtins.break 0"],
            Stop::UndefinedVariable if has_with && !self.wraps.contains(&Wrap::WithInteger) => vec!["nosuchname"],
            Stop::UndefinedVariable => return Ok(()),
        };
        for hole in holes {
            let source = self.source(hole);
            let view = ffi::debugger_view(&source, "a,b");
            let describe = |name: Name| println!("DISAGREE\n  source: {source}\n  debugger shows: {view}\n  meaning of {}: {:?}", name.text(), self.meaning(name));
            if view.starts_with("crash") {
                describe(Name::A);
                return Err("DebuggerDoesNotCrash");
            }
            let Some(shown) = view.strip_prefix("stop:") else {
                describe(Name::A);
                return Err("DebuggerStops");
            };
            for name in [Name::A, Name::B] {
                let visible = shown.split(';').find_map(|entry| entry.strip_prefix(&format!("{}=", name.text())));
                if self.skip_shadowed_names && self.is_lexical(name) && self.wraps.contains(&Wrap::WithForceable(name)) {
                    continue;
                }
                let agrees = match (visible, self.meaning(name)) {
                    (Some(visible), Outcome::Prints(expected)) => visible == expected,
                    (Some(_), _) => false,
                    //VC: a lazy `with` set is not shown by design (mapStaticEnvBindings skips thunks), so absence is only wrong for lexical names
                    (None, Outcome::Prints(_)) => !self.is_lexical(name),
                    (None, _) => true,
                };
                if !agrees {
                    describe(name);
                    return Err("DebuggerShowsWhatTheNameMeans");
                }
            }
        }
        Ok(())
    }
}

impl DebuggerScopes {
    //VC: does an explicit definition of the name enclose the stop?
    fn is_lexical(&self, name: Name) -> bool {
        self.wraps.iter().any(|wrap| *wrap == Wrap::LetValue(name) || *wrap == Wrap::LambdaValue(name))
    }
}

impl Explore for DebuggerScopes {
    fn events(&self, out: &mut Vec<Wrap>) {
        if self.wraps.len() < self.maximum {
            out.extend(Alphabet::Debugger { with_not_a_set: self.with_not_a_set }.wraps());
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

pub fn check_debugger(stop: Stop, with_not_a_set: bool, skip_shadowed_names: bool) -> bool {
    let started = std::time::Instant::now();
    let checker = klaw::checker(DebuggerScopes { wraps: vec![], stop, with_not_a_set, skip_shadowed_names, maximum: 3 })
        .cover("stops below a `with`", |state, _| matches!(state.wraps[..], [Wrap::WithForceable(_), Wrap::LetValue(_)]));
    report(checker.check(), started)
}
