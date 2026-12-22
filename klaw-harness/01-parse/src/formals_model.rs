//VC: function argument sets: a name may appear once, and not also as the @-name (manual: language/syntax.md, Functions)
use crate::run_nix;
use klaw::{Disabled, History};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    //VC: `name` or `name ? index`
    Formal(&'static str, bool),
    //VC: the @-name; offered once, and written before the set or after it
    AtName(&'static str, bool),
    //VC: a trailing `...`, offered once and last
    Ellipsis,
}

pub struct Observation {
    source: String,
    actual: Result<String, String>,
    duplicates: Vec<String>,
}

pub struct Formals {
    ignore_at_name: bool,
}

impl History for Formals {
    type Event = Event;
    type Observation = Observation;

    fn events(&self, history: &[Event], observation: &Observation, out: &mut Vec<Event>) {
        if !observation.duplicates.is_empty() || history.contains(&Event::Ellipsis) {
            return;
        }
        for name in ["a", "b", "c"] {
            out.extend([Event::Formal(name, false), Event::Formal(name, true)]);
            if !history.iter().any(|event| matches!(event, Event::AtName(..))) {
                out.extend([Event::AtName(name, false), Event::AtName(name, true)]);
            }
        }
        out.push(Event::Ellipsis);
    }

    fn replay(&self, history: &[Event]) -> Result<Observation, Disabled> {
        let mut formals = Vec::new();
        let mut names = Vec::new();
        let mut before = String::new();
        let mut after = String::new();
        let mut at_name = None;
        for (index, event) in history.iter().enumerate() {
            match event {
                Event::Formal(name, false) => formals.push(name.to_string()),
                Event::Formal(name, true) => formals.push(format!("{name} ? {index}")),
                Event::Ellipsis => formals.push("...".to_string()),
                Event::AtName(name, true) => before = format!("{name}@"),
                Event::AtName(name, false) => after = format!("@{name}"),
            }
            match event {
                Event::Formal(name, optional) => names.push((name.to_string(), *optional)),
                Event::AtName(name, _) => at_name = Some(name.to_string()),
                Event::Ellipsis => {}
            }
        }
        let source = format!("builtins.functionArgs ({before}{{ {} }}{after}: 0)", formals.join(", "));
        let duplicates = names
            .iter()
            .map(|(name, _)| name.clone())
            .chain(at_name.filter(|_| !self.ignore_at_name))
            .filter({
                let mut seen = std::collections::BTreeSet::new();
                move |name| !seen.insert(name.clone())
            })
            .collect();
        Ok(Observation { actual: run_nix(&source, false, false), source, duplicates })
    }

    fn invariant(&self, observation: &Observation) -> Result<(), &'static str> {
        let rejected = |message: &String| {
            observation
                .duplicates
                .iter()
                .any(|name| message.ends_with(&format!("duplicate formal function argument '{name}'")))
        };
        let verdict = match &observation.actual {
            Ok(_) if observation.duplicates.is_empty() => Ok(()),
            Ok(_) => Err("DuplicateFormalAccepted"),
            Err(message) if rejected(message) => Ok(()),
            Err(_) => Err("WrongFormalError"),
        };
        if verdict.is_err() {
            println!("{verdict:?}\n{}\n  nix: {:?}", observation.source, observation.actual);
        }
        verdict
    }

    fn quiet(&self, _: &Observation) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: check every argument set of up to `depth` parts
pub fn run(depth: usize, mutation: &str) {
    let model = Formals { ignore_at_name: mutation == "ignore-at-name" };
    let result = klaw::history(model, depth)
        .cover("a valid set", |_, seen| seen.actual.is_ok())
        .cover("a rejected set", |_, seen| seen.actual.is_err())
        .check();
    match result {
        Ok(coverage) => println!("formals pass: {:?}", coverage.stats),
        Err(error) => println!("formals FAIL: {error}"),
    }
}
