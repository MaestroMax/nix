//VC: Model 2: a callee applied to a list of arguments. The oracle applies ONE argument at a time, because the manual
//VC: defines functions of one argument, partial application, and `f x == f.__functor f x`. The real evaluator must give
//VC: the same result for every way of cutting the list into callFunction calls.
use crate::ffi;
use klaw::{Disabled, Explore, Machine};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Term {
    Number(usize),
    Throws,
    Identity,
    //VC: `x1: x2: ... xN: [ x1 ... xN ]`
    Curried(usize),
    //VC: primop with N parameters returning them as a list, unforced
    Gather(usize),
    //VC: primop with N parameters returning the last one
    Last(usize),
    //VC: `{ a ? 71, ... }@whole: x: [ a whole x ]`
    Pattern,
    //VC: `{ a = 72; }`
    PlainSet,
    //VC: `{ __functor = <term>; tag = 73; }`
    Functor(Box<Term>),
    //VC: a term applied to one argument inside the source text, so the callee starts as a partial application
    Applied(Box<Term>, Box<Term>),
}
use Term::*;

//VC: a value in weak head normal form, as the manual describes it
#[derive(Clone, Debug)]
enum Meaning {
    Number(usize),
    List(Vec<Term>),
    Function { of: Term, collected: Vec<Term> },
    PlainSet,
    Functor(Term),
}

type Outcome<T> = Result<T, String>;

impl Term {
    pub fn functor(call: Term) -> Term {
        Functor(Box::new(call))
    }

    pub fn applied(function: Term, argument: Term) -> Term {
        Applied(Box::new(function), Box::new(argument))
    }

    pub fn source(&self) -> String {
        match self {
            Number(number) => number.to_string(),
            Throws => "(throw \"thrown\")".into(),
            Identity => "(x: x)".into(),
            Curried(count) => {
                let names: Vec<String> = (1..=*count).map(|index| format!("x{index}")).collect();
                format!("({}: [ {} ])", names.join(": "), names.join(" "))
            }
            Gather(count) => format!("__gather{count}"),
            Last(count) => format!("__last{count}"),
            Pattern => "({ a ? 71, ... }@whole: x: [ a whole x ])".into(),
            PlainSet => "{ a = 72; }".into(),
            Functor(call) => format!("{{ __functor = {}; tag = 73; }}", call.source()),
            Applied(function, argument) => format!("({} {})", function.source(), argument.source()),
        }
    }

    fn meaning(&self) -> Outcome<Meaning> {
        Ok(match self {
            Number(number) => Meaning::Number(*number),
            Throws => return Err("error: thrown".into()),
            Identity | Curried(_) | Gather(_) | Last(_) | Pattern => Meaning::Function { of: self.clone(), collected: Vec::new() },
            PlainSet => Meaning::PlainSet,
            Functor(_) => Meaning::Functor(self.clone()),
            Applied(function, argument) => function.meaning()?.apply(argument, 0)?,
        })
    }

    fn render(&self) -> String {
        match self.meaning() {
            Ok(meaning) => meaning.render(),
            Err(message) => format!("<{message}>"),
        }
    }
}

impl Meaning {
    //VC: apply exactly one argument
    fn apply(self, argument: &Term, nesting: usize) -> Outcome<Meaning> {
        match self {
            Meaning::Function { of, mut collected } => {
                if of == Pattern && collected.is_empty() {
                    match argument.meaning()? {
                        Meaning::PlainSet | Meaning::Functor(_) => {}
                        Meaning::Number(number) => return Err(format!("error: expected a set but found an integer: {number}")),
                        Meaning::List(_) => return Err("error: expected a set but found a list".into()),
                        //VC: nix words the three kinds of function differently
                        Meaning::Function { of: Gather(_) | Last(_), collected } if collected.is_empty() => {
                            return Err("error: expected a set but found the built-in function".into());
                        }
                        Meaning::Function { of: Gather(_) | Last(_), .. } => {
                            return Err("error: expected a set but found the partially applied built-in function".into());
                        }
                        Meaning::Function { .. } => return Err("error: expected a set but found a function".into()),
                    }
                }
                collected.push(argument.clone());
                let wanted = match of {
                    Curried(count) | Gather(count) | Last(count) => count,
                    Pattern => 2,
                    _ => 1,
                };
                if collected.len() < wanted {
                    return Ok(Meaning::Function { of, collected });
                }
                match of {
                    Identity | Last(_) => collected[wanted - 1].meaning(),
                    Pattern => {
                        let default = if collected[0] == PlainSet { 72 } else { 71 };
                        collected.insert(0, Number(default));
                        Ok(Meaning::List(collected))
                    }
                    _ => Ok(Meaning::List(collected)),
                }
            }
            Meaning::Functor(set) => {
                let Functor(call) = &set else { unreachable!() };
                //VC: `{ __functor = self: self; }` never reaches a function, so applying it has no value
                if nesting > 100 {
                    return Err("error: stack overflow; max-call-depth exceeded".into());
                }
                call.meaning()?.apply(&set, nesting + 1)?.apply(argument, nesting + 1)
            }
            Meaning::Number(_) => Err("error: attempt to call something which is not a function but an integer".into()),
            Meaning::List(_) => Err("error: attempt to call something which is not a function but a list".into()),
            Meaning::PlainSet => Err("error: attempt to call something which is not a function but a set".into()),
        }
    }

    fn render(&self) -> String {
        match self {
            Meaning::Number(number) => number.to_string(),
            Meaning::List(items) => format!("[{} ]", items.iter().map(|item| format!(" {}", item.render())).collect::<String>()),
            Meaning::Function { .. } => "<function>".into(),
            Meaning::PlainSet => "{ a=72 }".into(),
            Meaning::Functor(Functor(call)) => format!("{{ __functor={} tag=73 }}", call.render()),
            Meaning::Functor(_) => unreachable!(),
        }
    }
}

//VC: messages end with a printed value whose exact form is not part of the rule, so errors compare by prefix
fn agrees(actual: &str, expected: &Outcome<String>) -> bool {
    match expected {
        Ok(value) => actual == value,
        Err(message) => actual.starts_with(message.as_str()),
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Application {
    pub callees: &'static [Term],
    pub argument_choices: &'static [Term],
    pub maximum_arguments: usize,
    //VC: arguments are numbers equal to their position, except for at most this many taken from `argument_choices`
    pub maximum_special_arguments: usize,
    pub callee: Option<Term>,
    pub arguments: Vec<Term>,
}

//VC: show only the call, not the fixed choices
impl std::fmt::Debug for Application {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.callee.as_ref().map(Term::source).unwrap_or_default())?;
        self.arguments.iter().try_for_each(|argument| write!(formatter, " {}", argument.source()))
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Choose(Term),
    Append(Term),
}

impl Application {
    fn expected(&self, arguments: &[Term]) -> Outcome<Meaning> {
        let mut value = self.callee.as_ref().unwrap().meaning()?;
        for argument in arguments {
            value = value.apply(argument, 0)?;
        }
        Ok(value)
    }

    pub fn succeeds(&self) -> bool {
        self.callee.is_some() && self.expected(&self.arguments).is_ok()
    }

    //VC: the expected error, or an empty string: used only by cover goals
    pub fn failure(&self) -> String {
        match self.callee {
            Some(_) => self.expected(&self.arguments).err().unwrap_or_default(),
            None => String::new(),
        }
    }

    //VC: the expected printed value, or an empty string: used only by cover goals
    pub fn result(&self) -> String {
        match self.callee {
            Some(_) => self.expected(&self.arguments).map(|meaning| meaning.render()).unwrap_or_default(),
            None => String::new(),
        }
    }
}

//VC: every way to cut `count` arguments into consecutive non-empty groups
fn compositions(count: usize) -> Vec<Vec<usize>> {
    if count == 0 {
        return vec![Vec::new()];
    }
    (0..1usize << (count - 1))
        .map(|cuts| {
            let mut groups = vec![1];
            for position in 0..count - 1 {
                if cuts >> position & 1 == 1 {
                    groups.push(1);
                } else {
                    *groups.last_mut().unwrap() += 1;
                }
            }
            groups
        })
        .collect()
}

impl Machine for Application {
    type Event = Event;
    type Output = ();

    fn step(&mut self, event: Event, _: &mut Vec<()>) -> Result<(), Disabled> {
        match event {
            Event::Choose(callee) if self.callee.is_none() => self.callee = Some(callee),
            //VC: an application that already failed stays failed, so it is not extended
            Event::Append(argument) if self.arguments.len() < self.maximum_arguments && self.succeeds() => self.arguments.push(argument),
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let Some(callee) = &self.callee else { return Ok(()) };
        let callee_source = callee.source();
        let sources: Vec<String> = self.arguments.iter().map(Term::source).collect();
        let arguments: Vec<&str> = sources.iter().map(String::as_str).collect();
        let expected = self.expected(&self.arguments).map(|meaning| meaning.render());
        let report = |how: String, actual: &str, expected: &Outcome<String>| {
            println!("  {callee_source} applied to {arguments:?} {how}\n    actual   {actual}\n    expected {expected:?}");
        };
        for groups in compositions(arguments.len()) {
            let actual = ffi::call_in_groups(&callee_source, &arguments, &groups);
            if !agrees(&actual, &expected) {
                report(format!("in groups {groups:?}"), &actual, &expected);
                return Err("GroupingDoesNotMatter");
            }
        }
        let actual = ffi::call_delayed(&callee_source, &arguments);
        if !agrees(&actual, &expected) {
            report("one delayed application each".into(), &actual, &expected);
            return Err("DelayedApplicationIsTheSame");
        }
        //VC: one partial application used three times: `p rest`, `p other`, `p rest`
        for split in 1..arguments.len() {
            let mut other = self.arguments[split..].to_vec();
            for (offset, argument) in other.iter_mut().enumerate() {
                *argument = Number(80 + offset);
            }
            let other_sources: Vec<String> = other.iter().map(Term::source).collect();
            let other_arguments: Vec<&str> = other_sources.iter().map(String::as_str).collect();
            let mut whole_other = self.arguments[..split].to_vec();
            whole_other.extend(other);
            let expected_other = self.expected(&whole_other).map(|meaning| meaning.render());
            let actual = ffi::call_shared_prefix(&callee_source, &arguments[..split], &arguments[split..], &other_arguments);
            for (index, wanted) in [&expected, &expected_other, &expected].into_iter().enumerate() {
                if !agrees(&actual[index], wanted) {
                    report(format!("sharing the first {split}, use {index}"), &actual[index], wanted);
                    return Err("PartialApplicationIsReusable");
                }
            }
        }
        Ok(())
    }
}

impl Explore for Application {
    fn events(&self, out: &mut Vec<Event>) {
        if self.callee.is_none() {
            out.extend(self.callees.iter().cloned().map(Event::Choose));
            return;
        }
        out.push(Event::Append(Number(self.arguments.len() + 1)));
        if self.arguments.iter().filter(|argument| !matches!(argument, Number(_))).count() < self.maximum_special_arguments {
            out.extend(self.argument_choices.iter().cloned().map(Event::Append));
        }
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}
