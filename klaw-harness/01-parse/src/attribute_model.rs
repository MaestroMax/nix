//VC: attribute definitions: paths, merging of set literals, duplicates, rec, inherit and dynamic names.
//VC: Rules come from language/syntax.md (attribute paths, inherit, rec) and tests/functional/lang
//VC: (parse-fail-dup-attrs-*, parse-okay-mixed-nested-attrs-*, eval-okay-regrettable-rec-attrset-merge).
use crate::{KnownBugs, run_nix};
use klaw::{Disabled, History};
use std::collections::{BTreeMap, BTreeSet};

type Name = &'static str;

//VC: one clause; `x` is the only top-level attribute, every constant depends on the clause's line
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    //VC: `x = {` or `x = rec {`, which also closes the previous literal
    Open { recursive: bool },
    //VC: inside the open literal
    Plain(Name),
    //VC: `c = a;`
    ReferenceToA,
    Inherit(Name),
    InheritFrom(&'static [Name]),
    Dynamic(Name),
    NestedPath(Name),
    //VC: `n = { inherit (source) names; };`
    NestedLiteral(&'static [Name]),
    //VC: at the top level, after closing the literal
    TopPath(Name),
    //VC: `x.c = a;`
    TopReferenceToA,
    TopDynamic(Name),
    TopNestedPath(Name),
    TopScalar,
}

impl Event {
    //VC: clauses that need an open `x = {` literal
    fn is_inside_literal(self) -> bool {
        matches!(
            self,
            Event::Plain(_) | Event::ReferenceToA | Event::Inherit(_) | Event::InheritFrom(_) | Event::Dynamic(_)
                | Event::NestedPath(_) | Event::NestedLiteral(_)
        )
    }
}

const EVENTS: [Event; 17] = [
    Event::Open { recursive: false },
    Event::Open { recursive: true },
    Event::Plain("a"),
    Event::Plain("b"),
    Event::ReferenceToA,
    Event::Inherit("a"),
    Event::InheritFrom(&["a"]),
    Event::InheritFrom(&["b", "c"]),
    Event::Dynamic("a"),
    Event::NestedPath("a"),
    Event::NestedLiteral(&["a"]),
    Event::NestedLiteral(&["b", "c"]),
    Event::TopPath("a"),
    Event::TopReferenceToA,
    Event::TopDynamic("b"),
    Event::TopNestedPath("b"),
    Event::TopScalar,
];

//VC: what one occurrence of an attribute path is defined as
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    Constant(usize),
    //VC: the variable `a`, found in the enclosing set if that is recursive
    ReferenceToA,
    //VC: the variable outside of the set, as `inherit` means
    Outside(Name),
    Set { recursive: bool },
}

#[derive(Clone, Debug)]
struct Occurrence {
    path: Vec<Name>,
    line: usize,
    content: Content,
    dynamic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InheritClause {
    //VC: which set literal the clause is written in, and which attribute that literal belongs to
    literal: usize,
    nested: bool,
    names: usize,
}

//VC: values of the variables around the whole expression
fn outside_value(name: Name) -> usize {
    900 + ["a", "b", "c", "n"].iter().position(|candidate| *candidate == name).unwrap()
}

//VC: value of `name` in the `inherit (...)` source written on `line`
fn source_value(line: usize, name: Name) -> usize {
    10 * line + ["a", "b", "c", "d"].iter().position(|candidate| *candidate == name).unwrap()
}

//VC: the source text and, independently of nix, the list of everything it defines
struct Program {
    source: String,
    occurrences: Vec<Occurrence>,
    inherit_clauses: Vec<InheritClause>,
}

//VC: render one clause per line and record what it means
fn build(history: &[Event]) -> Program {
    let mut source = String::from("let a = 900; b = 901; c = 902; n = 903; in {");
    let mut occurrences = Vec::new();
    let mut inherit_clauses = Vec::new();
    let mut open = false;
    let mut current_literal = 0;
    for (index, event) in history.iter().enumerate() {
        let line = index + 2;
        let constant = Content::Constant(10 * line);
        let values: String = ["a", "b", "c", "d"].map(|name| format!("{name} = {}; ", source_value(line, name))).concat();
        let from = format!("({{ {values}}})");
        source.push_str(if open && !event.is_inside_literal() { " };\n" } else { "\n" });
        open = event.is_inside_literal() || matches!(event, Event::Open { .. });
        let mut define = |path: &[Name], content: Content, dynamic: bool| {
            occurrences.push(Occurrence { path: path.to_vec(), line, content, dynamic });
        };
        let implied = Content::Set { recursive: false };
        let text = match *event {
            Event::Open { recursive } => {
                current_literal = line;
                define(&["x"], Content::Set { recursive }, false);
                format!("x = {}{{", if recursive { "rec " } else { "" })
            }
            Event::Plain(name) => {
                define(&["x", name], constant, false);
                format!("\"{name}\" = {};", 10 * line)
            }
            Event::ReferenceToA => {
                define(&["x", "c"], Content::ReferenceToA, false);
                "c = a;".to_string()
            }
            Event::Inherit(name) => {
                define(&["x", name], Content::Outside(name), false);
                format!("inherit {name};")
            }
            Event::InheritFrom(names) => {
                for name in names {
                    define(&["x", name], Content::Constant(source_value(line, name)), false);
                }
                inherit_clauses.push(InheritClause { literal: current_literal, nested: false, names: names.len() });
                format!("inherit {from} {};", names.join(" "))
            }
            Event::Dynamic(name) => {
                define(&["x", name], constant, true);
                format!("${{\"{name}\" + \"\"}} = {};", 10 * line)
            }
            Event::NestedPath(name) => {
                define(&["x", "n"], implied, false);
                define(&["x", "n", name], constant, false);
                format!("n.{name} = {};", 10 * line)
            }
            Event::NestedLiteral(names) => {
                define(&["x", "n"], implied, false);
                for name in names {
                    define(&["x", "n", name], Content::Constant(source_value(line, name)), false);
                }
                inherit_clauses.push(InheritClause { literal: line, nested: true, names: names.len() });
                format!("n = {{ inherit {from} {}; }};", names.join(" "))
            }
            Event::TopPath(name) => {
                define(&["x"], implied, false);
                define(&["x", name], constant, false);
                format!("x.${{\"{name}\"}} = {};", 10 * line)
            }
            Event::TopReferenceToA => {
                define(&["x"], implied, false);
                define(&["x", "c"], Content::ReferenceToA, false);
                "x.c = a;".to_string()
            }
            Event::TopDynamic(name) => {
                define(&["x"], implied, false);
                define(&["x", name], constant, true);
                format!("x.${{\"{name}\" + \"\"}} = {};", 10 * line)
            }
            Event::TopNestedPath(name) => {
                define(&["x"], implied, false);
                define(&["x", "n"], implied, false);
                define(&["x", "n", name], constant, false);
                format!("x.n.{name} = {};", 10 * line)
            }
            Event::TopScalar => {
                define(&["x"], constant, false);
                format!("x = {};", 10 * line)
            }
        };
        source.push_str(&text);
    }
    source.push_str(if open { " };" } else { "" });
    source.push_str("\n}");
    Program { source, occurrences, inherit_clauses }
}

//VC: an attribute that may not be defined twice: its path and every line defining it
#[derive(Clone, Debug, PartialEq, Eq)]
struct Conflict {
    path: Vec<Name>,
    lines: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expected {
    //VC: the printed value
    Value(String),
    //VC: the parser must reject one of these
    Duplicate(Vec<Conflict>),
    //VC: the evaluator must reject one of these, because the name is only known at run time
    DynamicDuplicate(Vec<Conflict>),
}

impl Program {
    //VC: every line that defines `path`, with what it is defined as
    fn definitions(&self, path: &[Name], dynamic: bool) -> Vec<&Occurrence> {
        self.occurrences.iter().filter(|occurrence| occurrence.path == path && occurrence.dynamic == dynamic).collect()
    }

    //VC: rule: an attribute may be defined repeatedly only if every definition is a set
    fn static_conflicts(&self) -> Vec<Conflict> {
        let paths: BTreeSet<_> = self.occurrences.iter().map(|occurrence| occurrence.path.clone()).collect();
        paths
            .into_iter()
            .filter_map(|path| {
                let definitions = self.definitions(&path, false);
                let sets = definitions.iter().filter(|one| matches!(one.content, Content::Set { .. })).count();
                (definitions.len() > 1 && sets < definitions.len())
                    .then(|| Conflict { lines: definitions.iter().map(|one| one.line).collect(), path })
            })
            .collect()
    }

    //VC: rule: a computed name may not collide with any other definition
    fn dynamic_conflicts(&self) -> Vec<Conflict> {
        let paths: BTreeSet<_> =
            self.occurrences.iter().filter(|one| one.dynamic).map(|occurrence| occurrence.path.clone()).collect();
        paths
            .into_iter()
            .filter_map(|path| {
                let lines: Vec<_> =
                    self.occurrences.iter().filter(|one| one.path == path).map(|occurrence| occurrence.line).collect();
                (lines.len() > 1).then_some(Conflict { path, lines })
            })
            .collect()
    }

    //VC: rule: the first definition decides whether the whole set is recursive (nix issue 9020)
    fn is_recursive(&self, path: &[Name], mutation: &str) -> bool {
        let definitions = self.definitions(path, false);
        let recursive = |occurrence: &&Occurrence| matches!(occurrence.content, Content::Set { recursive: true });
        if mutation == "rec-applies-if-any" {
            return definitions.iter().any(recursive);
        }
        definitions.first().is_some_and(recursive)
    }

    //VC: value of a scalar inside the set at `parent`
    fn scalar(&self, parent: &[Name], content: Content, mutation: &str) -> usize {
        match content {
            Content::Constant(value) => value,
            Content::Outside(name) => outside_value(name),
            Content::ReferenceToA => {
                let sibling = [parent, &["a"]].concat();
                match self.definitions(&sibling, false).first() {
                    Some(found) if self.is_recursive(parent, mutation) => self.scalar(parent, found.content, mutation),
                    _ => outside_value("a"),
                }
            }
            Content::Set { .. } => unreachable!("a set is not a scalar"),
        }
    }

    //VC: print the set at `path`; every attribute carries the line that defined it first
    fn print(&self, path: &[Name], mutation: &str) -> String {
        let mut children: BTreeMap<Name, String> = BTreeMap::new();
        for occurrence in &self.occurrences {
            if occurrence.path.len() != path.len() + 1 || !occurrence.path.starts_with(path) {
                continue;
            }
            children.entry(occurrence.path[path.len()]).or_insert_with(|| {
                let value = match occurrence.content {
                    Content::Set { .. } => self.print(&occurrence.path, mutation),
                    content => self.scalar(path, content, mutation).to_string(),
                };
                format!("@{} = {value}", occurrence.line)
            });
        }
        let body: String = children.iter().map(|(name, value)| format!("{name}{value}; ")).collect();
        format!("{{ {body}}}")
    }

    //VC: the complete expected outcome
    fn expected(&self, mutation: &str) -> Expected {
        let duplicates = self.static_conflicts();
        if !duplicates.is_empty() {
            return Expected::Duplicate(duplicates);
        }
        let duplicates = self.dynamic_conflicts();
        if !duplicates.is_empty() {
            return Expected::DynamicDuplicate(duplicates);
        }
        Expected::Value(self.print(&[], mutation))
    }

    //VC: trigger of the confirmed bug: a later literal for the same attribute has one `inherit (...)` clause with
    //VC: two or more names, and an earlier literal already has an `inherit (...)` clause
    fn merges_shared_inherit_source(&self) -> bool {
        self.inherit_clauses.iter().any(|later| {
            later.names > 1
                && self
                    .inherit_clauses
                    .iter()
                    .any(|earlier| earlier.nested == later.nested && earlier.literal < later.literal)
        })
    }
}

//VC: check an error against the conflicts it may name: "<line>|<prefix>attribute '<path>' already defined at «string»:<line>:.."
fn names_a_conflict(message: &str, conflicts: &[Conflict], prefix: &str) -> Result<(), &'static str> {
    let Some((line, text)) = message.split_once('|') else { return Err("UnexpectedErrorOrCrash") };
    let Some(rest) = text.strip_prefix(prefix) else { return Err("UnexpectedErrorOrCrash") };
    let Some((path, previous)) = rest.split_once("' already defined at «string»:") else {
        return Err("UnexpectedErrorOrCrash");
    };
    let line: usize = line.parse().unwrap();
    let previous: usize = previous.split(':').next().unwrap().parse().unwrap();
    let reported: Vec<&str> = path.split('.').collect();
    let Some(conflict) = conflicts.iter().find(|conflict| conflict.path.ends_with(&reported)) else {
        return Err("DuplicateErrorNamesWrongAttribute");
    };
    let lines = &conflict.lines;
    //VC: one clause can hold both definitions only in `inherit a a`, which the alphabet does not offer
    //VC: computed names are added after all static ones, so there the earlier definition may be on a later line
    let ordered = if prefix.starts_with("dynamic") { previous != line } else { previous < line };
    if lines.contains(&line) && lines.contains(&previous) && ordered {
        Ok(())
    } else {
        Err("DuplicateErrorHasWrongPosition")
    }
}

pub struct Observation {
    program: Program,
    expected: Expected,
    actual: Result<String, String>,
    skipped: bool,
}

pub struct Attributes {
    //VC: only reported, never read by a rule: how the known bug showed itself as (crash, wrong value)
    known_bug_effects: std::rc::Rc<std::cell::Cell<(usize, usize)>>,
    known_bugs: KnownBugs,
    mutation: String,
}

impl History for Attributes {
    type Event = Event;
    type Observation = Observation;

    fn events(&self, history: &[Event], observation: &Observation, out: &mut Vec<Event>) {
        //VC: a rejected program stays rejected whatever is appended
        if !matches!(observation.expected, Expected::Value(_)) {
            return;
        }
        let open = history.last().is_some_and(|last| last.is_inside_literal() || matches!(last, Event::Open { .. }));
        out.extend(EVENTS.iter().filter(|event| open || !event.is_inside_literal()));
        //VC: a third source is only needed to turn the crash into a silently wrong value
        if open && self.known_bugs == KnownBugs::FindWrongValue {
            out.push(Event::InheritFrom(&["d"]));
        }
    }

    fn replay(&self, history: &[Event]) -> Result<Observation, Disabled> {
        let program = build(history);
        let expected = program.expected(&self.mutation);
        let skipped = self.known_bugs != KnownBugs::Hunt
            && matches!(expected, Expected::Value(_))
            && program.merges_shared_inherit_source();
        let actual = run_nix(&program.source, true, skipped || self.known_bugs == KnownBugs::Hunt);
        if skipped {
            let (crashes, wrong_values) = self.known_bug_effects.get();
            self.known_bug_effects.set(if actual.is_err() { (crashes + 1, wrong_values) } else { (crashes, wrong_values + 1) });
        }
        Ok(Observation { program, expected, actual, skipped })
    }

    fn invariant(&self, observation: &Observation) -> Result<(), &'static str> {
        //VC: requiring a difference shows that the trigger is exact, so nothing else hides behind it
        if observation.skipped {
            let as_documented = matches!((&observation.expected, &observation.actual),
                (Expected::Value(expected), Ok(actual)) if expected == actual);
            return if as_documented { Err("KnownBugTriggerIsExact") } else { Ok(()) };
        }
        let verdict = match (&observation.expected, &observation.actual) {
            (Expected::Value(expected), Ok(actual)) if expected == actual => Ok(()),
            (Expected::Value(_), Ok(_)) => Err("ValueOrPositionDiffers"),
            (Expected::Value(_), Err(_)) => Err("ValidSetRejectedOrCrashed"),
            (Expected::Duplicate(_) | Expected::DynamicDuplicate(_), Ok(_)) => Err("DuplicateAccepted"),
            (Expected::Duplicate(conflicts), Err(message)) => names_a_conflict(message, conflicts, "attribute '"),
            (Expected::DynamicDuplicate(conflicts), Err(message)) => {
                names_a_conflict(message, conflicts, "dynamic attribute '")
            }
        };
        if let Err(rule) = verdict {
            println!(
                "{rule}\n{}\n  nix      {:?}\n  expected {:?}",
                observation.program.source, observation.actual, observation.expected
            );
        }
        verdict
    }

    //VC: rejected programs are the only ones that end early
    fn quiet(&self, observation: &Observation) -> Result<(), &'static str> {
        if matches!(observation.expected, Expected::Value(_)) { Err("Deadlock") } else { Ok(()) }
    }
}

//VC: check every program of up to `depth` clauses
pub fn run(known_bugs: KnownBugs, depth: usize, mutation: &str) {
    let accepted = |seen: &Observation| !seen.skipped && seen.actual.is_ok();
    let literals_with_inherit = |seen: &Observation, nested: bool| {
        let clauses = seen.program.inherit_clauses.iter().filter(|clause| clause.nested == nested);
        clauses.map(|clause| clause.literal).collect::<BTreeSet<_>>().len()
    };
    let rejected_path = |seen: &Observation, path: &[Name]| match &seen.expected {
        Expected::Duplicate(conflicts) => conflicts.iter().any(|conflict| conflict.path == path),
        _ => false,
    };
    let sets = |seen: &Observation, path: &[Name]| -> Vec<bool> {
        let definitions = seen.program.definitions(path, false);
        definitions.iter().map(|one| matches!(one.content, Content::Set { recursive: true })).collect()
    };
    let known_bug_effects = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let model = Attributes { known_bug_effects: known_bug_effects.clone(), known_bugs, mutation: mutation.to_string() };
    if known_bugs == KnownBugs::FindWrongValue {
        let found = klaw::history(model, depth).find(|_, seen| match (&seen.expected, &seen.actual) {
            (Expected::Value(expected), Ok(actual)) if expected != actual => {
                println!("{}\n  nix      {actual}\n  expected {expected}", seen.program.source);
                true
            }
            _ => false,
        });
        println!("shortest silently wrong value: {found:?}");
        return;
    }
    let result = klaw::history(model, depth)
        .cover("two literals merge, both with inherit-from", |_, seen| {
            accepted(seen) && literals_with_inherit(seen, false) == 2
        })
        .cover("nested literals merge, both with inherit-from", |_, seen| {
            accepted(seen) && literals_with_inherit(seen, true) == 2
        })
        .cover("literal with inherit-from merges into one without", |_, seen| {
            accepted(seen) && sets(seen, &["x"]).len() == 2 && literals_with_inherit(seen, false) == 1
        })
        .cover("path through a scalar is rejected", |_, seen| rejected_path(seen, &["x"]))
        .cover("merge finds a duplicate one level down", |_, seen| rejected_path(seen, &["x", "a"]))
        .cover("merge finds a duplicate two levels down", |_, seen| {
            rejected_path(seen, &["x", "n", "b"]) || rejected_path(seen, &["x", "n", "a"])
        })
        .cover("later rec marker is dropped", |_, seen| accepted(seen) && sets(seen, &["x"]) == [false, true])
        .cover("first rec marker applies to a later path", |_, seen| {
            accepted(seen) && sets(seen, &["x"]) == [true, false]
                && seen.program.source.contains("x.c = a;")
                && seen.program.definitions(&["x", "a"], false).len() == 1
        })
        .cover("dynamic attributes of two literals merge", |_, seen| {
            accepted(seen) && sets(seen, &["x"]).len() == 2
                && seen.program.occurrences.iter().filter(|one| one.dynamic).count() == 2
        })
        .cover("dynamic duplicate", |_, seen| matches!(seen.expected, Expected::DynamicDuplicate(_)))
        .cover("known bug trigger", |_, seen| seen.skipped || known_bugs == KnownBugs::Hunt)
        .check();
    match result {
        Ok(coverage) => {
            println!("attributes pass: {:?}", coverage.stats);
            println!("  known bug (crashes, wrong values): {:?}", known_bug_effects.get());
            for witness in &coverage.witnesses {
                println!("  cover {:?}: {:?}", witness.name, witness.path);
            }
        }
        Err(error) => println!("attributes FAIL: {error}"),
    }
}
