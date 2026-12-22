//VC: Model "laziness": the state is a program under construction in postfix order; every complete closed program is
//VC: evaluated by nix, written in six call styles, and compared with the reference interpreter.
use crate::language::{CALL_STYLES, CallStyle, Interpreter, Situations, Term, render};
use crate::{count_evaluation, ffi};
use klaw::{Disabled, Explore, Machine};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Construct {
    One,
    VariableX,
    VariableY,
    Throw,
    LambdaX,
    LambdaY,
    Attempt,
    Event,
    Call,
    Sequence,
    Plus,
    LetX,
    LetY,
    WithX,
    LetBoth,
}

use Construct::*;

impl Construct {
    //VC: how many finished terms this construct takes from the stack
    fn operands(self) -> usize {
        match self {
            One | VariableX | VariableY | Throw => 0,
            LambdaX | LambdaY | Attempt | Event => 1,
            Call | Sequence | Plus | LetX | LetY | WithX => 2,
            LetBoth => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    pub vocabulary: &'static [Construct],
    pub nodes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Program {
    limits: Limits,
    nodes: usize,
    stack: Vec<Rc<Term>>,
}

thread_local! { static PROGRAMS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
thread_local! { pub static LAST_MISMATCH: RefCell<String> = const { RefCell::new(String::new()) }; }

impl Program {
    fn feasible(&self, construct: Construct) -> bool {
        let operands = construct.operands();
        //VC: every binary node removes one entry, LetBoth removes two, so one node can close at most two entries
        let stack_after = self.stack.len() + 1 - operands.min(self.stack.len());
        let most_closed_per_node = if self.limits.vocabulary.contains(&LetBoth) { 2 } else { 1 };
        self.stack.len() >= operands
            && self.nodes + 1 + (stack_after - 1).div_ceil(most_closed_per_node) <= self.limits.nodes
    }

    //VC: the finished program, if this state is one
    fn finished(&self) -> Option<&Rc<Term>> {
        match &self.stack[..] {
            [only] if only.closed(0) => Some(only),
            _ => None,
        }
    }
}

impl Machine for Program {
    type Event = Construct;
    type Output = ();

    fn step(&mut self, construct: Construct, _: &mut Vec<()>) -> Result<(), Disabled> {
        if !self.feasible(construct) {
            return Err(Disabled);
        }
        let mut operands = self.stack.split_off(self.stack.len() - construct.operands()).into_iter();
        let mut next = || operands.next().unwrap();
        let term = match construct {
            One => Term::One,
            VariableX => Term::Variable(0),
            VariableY => Term::Variable(1),
            Throw => Term::Throw,
            LambdaX => Term::Lambda(0, next()),
            LambdaY => Term::Lambda(1, next()),
            Attempt => Term::Attempt(next()),
            Event => Term::Event(next()),
            Call => Term::Call(next(), next()),
            Sequence => Term::Sequence(next(), next()),
            Plus => Term::Plus(next(), next()),
            LetX => Term::Let(0, next(), next()),
            LetY => Term::Let(1, next(), next()),
            WithX => Term::With(0, next(), next()),
            LetBoth => Term::LetBoth(next(), next(), next()),
        };
        self.stack.push(Rc::new(term));
        self.nodes += 1;
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let Some(program) = self.finished() else { return Ok(()) };
        let expected = Interpreter::new().run(program);
        PROGRAMS.set(PROGRAMS.get() + 1);
        let has_call = program.any(&|term| matches!(term, Term::Call(..)));
        for style in CALL_STYLES {
            if style != CallStyle::Plain && !has_call {
                break;
            }
            let mut source = String::new();
            render(program, 0, style, &mut source);
            count_evaluation();
            let actual = ffi::force_twice(&source);
            if actual != expected {
                LAST_MISMATCH.set(format!("{style:?}\n  source   {source}\n  expected {expected}\n  actual   {actual}"));
                let [expected, actual] = [&expected, &actual].map(|text| text.split(';').collect::<Vec<_>>());
                return Err(if actual.len() != 4 {
                    "ProgramIsAccepted"
                } else if style != CallStyle::Plain {
                    "CallGroupingDoesNotMatter"
                } else if expected[0] != actual[0] {
                    "ResultMatchesCallByNeed"
                } else if expected[1] != actual[1] {
                    "OnlyNeededPartsRunAndOnlyOnce"
                } else {
                    "SecondForceGivesTheSame"
                });
            }
        }
        Ok(())
    }
}

impl Explore for Program {
    fn events(&self, out: &mut Vec<Construct>) {
        out.extend(self.limits.vocabulary.iter().copied().filter(|construct| self.feasible(*construct)));
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

const EVERYTHING: &[Construct] = &[
    One, VariableX, VariableY, Throw, LambdaX, LambdaY, Attempt, Event, Call, Sequence, Plus, LetX, LetY, WithX, LetBoth,
];
const SHARING: &[Construct] = &[VariableX, Throw, LambdaX, Attempt, Event, Call, Sequence, LetX];
const CALLS: &[Construct] = &[One, VariableX, VariableY, Throw, LambdaX, LambdaY, Event, Call];
const RECURSION: &[Construct] = &[One, VariableX, VariableY, LambdaY, Attempt, Call, LetX];

//VC: run the reference interpreter for its record of interesting situations
fn reaches(program: &Program, goal: impl Fn(&Situations, &Term) -> bool) -> bool {
    program.finished().is_some_and(|term| {
        let interpreter = Interpreter::new();
        interpreter.run(term);
        goal(&interpreter.situations.get(), term)
    })
}

//VC: a call written with two or more arguments
fn merged_call(term: &Term) -> bool {
    matches!(term, Term::Call(function, _) if matches!(**function, Term::Call(..)))
}

pub fn check() -> bool {
    let mut passed = true;
    if std::env::var("AUDIT").is_ok() {
        //VC: check the model itself (repeatability, refusals, hashing) on a smaller instance; panics on a problem
        for (vocabulary, nodes) in [(EVERYTHING, 4), (SHARING, 6)] {
            let stats = klaw::checker(Program { limits: Limits { vocabulary, nodes }, nodes: 0, stack: vec![] }).audit().check();
            println!("laziness audit, {nodes} nodes: {:?}", stats.map_err(|error| error.to_string()));
        }
    }
    let scale = std::env::var("NODES").ok().and_then(|text| text.parse::<usize>().ok()).unwrap_or(0);
    for (name, vocabulary, nodes) in
        [("everything", EVERYTHING, 6 + scale), ("sharing", SHARING, 8 + scale), ("calls", CALLS, 8 + scale), ("recursion", RECURSION, 8 + scale)]
    {
        let start = std::time::Instant::now();
        let init = Program { limits: Limits { vocabulary, nodes }, nodes: 0, stack: vec![] };
        let checker = klaw::checker(init)
            .cover("cycle through a variable", |program, _| reaches(program, |situations, _| situations.cycle || name == "calls"))
            .cover("argument merged into an existing call", |program, _| {
                reaches(program, |_, term| term.any(&merged_call))
            })
            .cover("shared result used twice", |program, _| {
                reaches(program, |situations, _| situations.reused_result)
            })
            .cover("unused failing argument", |program, _| {
                reaches(program, |situations, term| {
                    situations.unused_failure && term.any(&|term| matches!(term, Term::Call(..)))
                }) || name == "recursion"
            })
            .cover("failure caught, then forced again", |program, _| {
                reaches(program, |situations, _| situations.caught && situations.reused_failure) || name != "sharing"
            })
            .cover("runaway recursion", |program, _| {
                name != "recursion" || reaches(program, |situations, _| situations.overflow)
            })
            .cover("variable from with", |program, _| {
                reaches(program, |situations, _| situations.dynamic_lookup) || name != "everything"
            });
        match checker.check() {
            Ok(covered) => {
                println!("laziness/{name}: PASS, up to {nodes} nodes, {:?}, {:?}", covered.stats, start.elapsed());
                println!("  programs checked so far in all vocabularies: {}", PROGRAMS.get());
                for goal in ["shared result used twice", "failure caught, then forced again", "runaway recursion"] {
                    println!("  reached {goal:?}: {:?}", covered.witness(goal).unwrap().events);
                }
            }
            Err(error) => {
                passed = false;
                println!("laziness/{name}: FAIL {error}\n  last mismatch {}", LAST_MISMATCH.take());
            }
        }
    }
    passed
}
