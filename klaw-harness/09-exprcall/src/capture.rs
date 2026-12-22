//VC: Model "capture": the state is a list of arguments for one call. It checks every way maybeThunk can capture an
//VC: argument (constants, bound variables, with, forward references, inherit, new thunks) for one to six arguments, which
//VC: crosses the inline capacity (4) of the small vector in ExprCall::eval.
use crate::{count_evaluation, ffi};
use klaw::{Disabled, Explore, Machine};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Integer,
    Float,
    Text,
    Path,
    EmptyList,
    List,
    NewThunk,
    Throwing,
    LetVariable,
    LambdaVariable,
    WithVariable,
    //VC: a let binding that only renames a binding defined after it, so its slot is still empty when captured
    ForwardAlias,
    //VC: a formal argument whose default names a later formal argument
    FormalDefault,
    Inherited,
    InheritedFrom,
    //VC: the identifier "or", which the grammar turns into an ExprCall of its own
    OrIdentifier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Argument {
    kind: Kind,
    uses: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Arguments {
    kinds: &'static [Kind],
    uses: &'static [u8],
    limit: usize,
    arguments: Vec<Argument>,
}

use Kind::*;

const EVERY_KIND: &[Kind] = &[
    Integer, Float, Text, Path, EmptyList, List, NewThunk, Throwing, LetVariable, LambdaVariable, WithVariable,
    ForwardAlias, FormalDefault, Inherited, InheritedFrom, OrIdentifier,
];
const FEW_KINDS: &[Kind] = &[Integer, NewThunk, LetVariable, Throwing];

thread_local! { static LAST_MISMATCH: RefCell<String> = const { RefCell::new(String::new()) }; }

impl Arguments {
    //VC: the call in source form. style 0: f a b; 1: ((f a) b); 2: the first argument applied through a let
    fn render(&self, style: usize) -> String {
        let mut before = String::new();
        let mut after = String::new();
        let mut inherit_scope = String::new();
        let mut texts = Vec::new();
        for (index, argument) in self.arguments.iter().enumerate() {
            let event = format!("(__event {index} {index})");
            texts.push(match argument.kind {
                Integer => format!("{}", index + 100),
                Float => format!("{index}.5"),
                Text => format!("\"text{index}\""),
                Path => format!("/path{index}"),
                EmptyList => "[ ]".into(),
                List => format!("[ {event} ]"),
                NewThunk => event,
                Throwing => format!("(throw \"{index}\")"),
                LetVariable => {
                    before += &format!("let bound{index} = {event}; in ");
                    format!("bound{index}")
                }
                LambdaVariable => {
                    before += &format!("(parameter{index}: ");
                    after = format!(") {event}{after}");
                    format!("parameter{index}")
                }
                WithVariable => {
                    before += &format!("with {{ dynamic{index} = {event}; }}; ");
                    format!("dynamic{index}")
                }
                ForwardAlias => {
                    before += &format!("let alias{index} = later{index}; later{index} = {event}; in ");
                    format!("alias{index}")
                }
                FormalDefault => {
                    before += &format!("({{ first{index} ? second{index}, second{index} ? {event} }}: ");
                    after = format!(") {{ }}{after}");
                    format!("first{index}")
                }
                Inherited => {
                    inherit_scope += &format!("outer{index} = {event}; ");
                    before += &format!("let copied{index} = {{ inherit outer{index}; }}.outer{index}; in ");
                    format!("copied{index}")
                }
                InheritedFrom => {
                    before += &format!("let inherit ({{ taken{index} = {event}; }}) taken{index}; in ");
                    format!("taken{index}")
                }
                OrIdentifier => {
                    before += &format!("let or = {event}; in ");
                    "or".into()
                }
            });
        }
        let parameters: String = (0..texts.len()).map(|index| format!("a{index}: ")).collect();
        let used: String = (0..texts.len())
            .flat_map(|index| (0..self.arguments[index].uses).map(move |_| format!("a{index} ")))
            .collect();
        let callee = format!("({parameters}[ {used}])");
        let call = match style {
            0 => format!("{callee} {}", texts.join(" ")),
            1 => texts.iter().fold(callee, |function, text| format!("({function} {text})")),
            _ => format!("let partial = {callee} {}; in partial {}", texts[0], texts[1..].join(" ")),
        };
        format!("let {inherit_scope} in {before}({call}){after}")
    }

    //VC: from the language manual: only used arguments run, each once, in the order the list is walked
    fn expected(&self) -> String {
        let mut values = Vec::new();
        let mut events: Vec<String> = Vec::new();
        for (index, argument) in self.arguments.iter().enumerate() {
            for use_number in 0..argument.uses {
                let runs = !matches!(argument.kind, Integer | Float | Text | Path | EmptyList | Throwing);
                if runs && use_number == 0 {
                    events.push(index.to_string());
                }
                values.push(match argument.kind {
                    Integer => format!("{}", index + 100),
                    Float => format!("{index}.5"),
                    Text => format!("\"text{index}\""),
                    Path => format!("/path{index}"),
                    EmptyList => "[ ]".into(),
                    List => format!("[ {index} ]"),
                    Throwing => return format!("throw {index};{}", events.join(" ")),
                    _ => format!("{index}"),
                });
            }
        }
        let values: String = values.iter().map(|value| format!("{value} ")).collect();
        format!("[ {values}];{}", events.join(" "))
    }
}

impl Machine for Arguments {
    type Event = Argument;
    type Output = ();

    fn step(&mut self, argument: Argument, _: &mut Vec<()>) -> Result<(), Disabled> {
        //VC: "f a or" means f (a or), a documented oddity, so "or" is only offered as the first argument
        let misplaced_or = argument.kind == OrIdentifier && !self.arguments.is_empty();
        if self.arguments.len() == self.limit || misplaced_or {
            return Err(Disabled);
        }
        self.arguments.push(argument);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        if self.arguments.is_empty() {
            return Ok(());
        }
        let expected = self.expected();
        for style in 0..3 {
            let source = self.render(style);
            count_evaluation();
            let actual = ffi::force_deeply(&source);
            if actual != expected {
                LAST_MISMATCH.set(format!("\n  source   {source}\n  expected {expected}\n  actual   {actual}"));
                return Err(if style == 0 { "ArgumentsAreCapturedFaithfully" } else { "CallGroupingDoesNotMatter" });
            }
        }
        Ok(())
    }
}

impl Explore for Arguments {
    fn events(&self, out: &mut Vec<Argument>) {
        if self.arguments.len() < self.limit {
            for kind in self.kinds.iter().filter(|kind| **kind != OrIdentifier || self.arguments.is_empty()) {
                out.extend(self.uses.iter().map(|uses| Argument { kind: *kind, uses: *uses }));
            }
        }
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

pub fn check() -> bool {
    let mut passed = true;
    for (name, kinds, uses, limit) in [
        ("every kind", EVERY_KIND, &[0, 1, 2][..], 3),
        ("past the inline capacity", FEW_KINDS, &[0, 1][..], 5),
        ("six arguments", &[NewThunk, LetVariable, Integer][..], &[0, 1][..], 6),
    ] {
        let start = std::time::Instant::now();
        let init = Arguments { kinds, uses, limit, arguments: vec![] };
        let result = klaw::checker(init)
            .cover("unused failing argument", |state, _| {
                state.arguments.iter().any(|argument| argument.kind == Throwing && argument.uses == 0) || limit == 6
            })
            .cover("arguments at the limit", |state, _| state.arguments.len() == limit)
            .cover("one variable used and another not", |state, _| {
                [0, 1].iter().all(|uses| state.arguments.contains(&Argument { kind: LetVariable, uses: *uses }))
            })
            .check();
        match result {
            Ok(covered) => println!("capture/{name}: PASS, {:?}, {:?}", covered.stats, start.elapsed()),
            Err(error) => {
                passed = false;
                println!("capture/{name}: FAIL {error}{}", LAST_MISMATCH.take());
            }
        }
    }
    passed
}
