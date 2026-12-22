use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeSet;

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Debug)]
    struct Observation {
        fresh: String,
        shared: String,
        name_evaluations: Vec<u32>,
    }
    #[derive(Clone, Debug)]
    struct FinalSelect {
        name: String,
        is_attrs: bool,
        has_name: bool,
        attrs: String,
        whole: String,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn evaluate_forms(source: &str, probe_count: u32) -> Result<Vec<Observation>>;
        fn final_select(source: &str) -> Result<FinalSelect>;
    }
}

const DEFAULT_VALUE: &str = "{ b = 9; }";
const DEFAULT_TEXT: &str = "{b=9;}";

//VC: innermost values; every kind reaches select through a different forceValue branch
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Leaf {
    Integer,
    IntegerThunk,
    Function,
    Throwing,
    InfiniteRecursion,
}

//VC: a value: a leaf, or a set with an optional nested `a` and an optional leaf `b`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Shape {
    Leaf(Leaf),
    Set { a: Option<Box<Shape>>, b: Option<Leaf> },
}

//VC: one component of an attribute path
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    StaticA,
    StaticB,
    DynamicA,
    DynamicThrowing,
    DynamicInteger,
    DynamicWithContext,
}

//VC: which rules a run checks, constant during a run
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Rules {
    Semantics,
    NamesEvaluatedOnce,
    SameErrorAsHasAttr,
    FinalSelectContract,
    ReplDocAssertion,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Selection {
    shape: Shape,
    path: Vec<Part>,
    wraps: usize,
    rules: Rules,
    limits: (usize, usize),
}

#[derive(Clone, Debug)]
enum Event {
    StartFrom(Leaf),
    WrapInSet { sibling: Option<Leaf> },
    AppendPart(Part),
}

//VC: what the manual allows a form to do: any one of `outcomes`, evaluating name i between `names[i].0` and `names[i].1` times
#[derive(Debug)]
struct Allowed {
    outcomes: BTreeSet<String>,
    names: Vec<(u32, u32)>,
}

//VC: where the walk along the path ends, before `?`, `.` or `or` give it a meaning
#[derive(Debug)]
enum Walk<'a> {
    Found(&'a Shape),
    Missing(&'static str),
    NotASet(&'a Shape),
    Failed(BTreeSet<String>),
}

impl Leaf {
    //VC: nix source of the leaf
    fn source(self) -> &'static str {
        match self {
            Leaf::Integer => "1",
            Leaf::IntegerThunk => "(if true then 2 else 0)",
            Leaf::Function => "(argument: argument)",
            Leaf::Throwing => "(throw \"leaf\")",
            Leaf::InfiniteRecursion => "(let loop = loop; in loop)",
        }
    }

    //VC: the leaf as the shim prints it; errors start with `!`
    fn text(self) -> &'static str {
        match self {
            Leaf::Integer => "1",
            Leaf::IntegerThunk => "2",
            Leaf::Function => "<function>",
            Leaf::Throwing => "!leaf",
            Leaf::InfiniteRecursion => "!infinite recursion encountered",
        }
    }
}

impl Shape {
    //VC: nix source of the value
    fn source(&self) -> String {
        match self {
            Shape::Leaf(leaf) => leaf.source().to_string(),
            Shape::Set { a, b } => format!(
                "{{ {}{}}}",
                a.as_ref().map(|value| format!("a = {}; ", value.source())).unwrap_or_default(),
                b.as_ref().map(|value| format!("b = {}; ", value.source())).unwrap_or_default()
            ),
        }
    }

    //VC: the value as the shim prints it
    fn text(&self) -> String {
        match self {
            Shape::Leaf(leaf) => leaf.text().to_string(),
            Shape::Set { a, b } => format!(
                "{{{}{}}}",
                a.as_ref().map(|value| format!("a={};", value.text())).unwrap_or_default(),
                b.as_ref().map(|value| format!("b={};", value.text())).unwrap_or_default()
            ),
        }
    }

    //VC: the error that forcing this value raises, if any
    fn error(&self) -> Option<String> {
        Some(self.text()).filter(|text| text.starts_with('!'))
    }
}

impl Part {
    //VC: nix source of the component; dynamic ones report each evaluation to the probe
    fn source(self, index: usize) -> String {
        let name = match self {
            Part::StaticA => return "a".to_string(),
            Part::StaticB => return "b".to_string(),
            Part::DynamicA => "\"a\"".to_string(),
            Part::DynamicThrowing => format!("(throw \"name{index}\")"),
            Part::DynamicInteger => "7".to_string(),
            Part::DynamicWithContext => {
                "(builtins.appendContext \"a\" { ${builtins.storeDir + \"/00000000000000000000000000000000-x\"} = { path = true; }; })".to_string()
            }
        };
        format!("${{__probe {index} {name}}}")
    }

    fn is_dynamic(self) -> bool {
        !matches!(self, Part::StaticA | Part::StaticB)
    }

    //VC: the attribute name, or the error its evaluation raises
    fn name(self, index: usize) -> Result<&'static str, String> {
        match self {
            Part::StaticA | Part::DynamicA => Ok("a"),
            Part::StaticB => Ok("b"),
            Part::DynamicThrowing => Err(format!("!name{index}")),
            Part::DynamicInteger => Err("!expected a string but found an integer".to_string()),
            Part::DynamicWithContext => Err("!the string 'a' is not allowed to refer to a store path".to_string()),
        }
    }
}

//VC: nix source of an attribute path
fn path_source(path: &[Part]) -> String {
    path.iter().enumerate().map(|(index, part)| part.source(index)).collect::<Vec<_>>().join(".")
}

//VC: drop the variable tail of messages that print a value or a store path
fn normalize(outcome: &str) -> String {
    for prefix in [
        "!expected a string but found an integer",
        "!the string 'a' is not allowed to refer to a store path",
        "!expected a set but found an integer",
        "!expected a set but found a function",
    ] {
        if outcome.starts_with(prefix) {
            return prefix.to_string();
        }
    }
    outcome.to_string()
}

//VC: oracle, from the manual (operators.md, "Attribute selection" and "Has attribute"): follow the path one
//VC: component at a time; a component is needed only if every earlier one was found. When both the name and the
//VC: value at a component fail, the manual does not say which error wins, so both are allowed.
fn walk<'a>(value: &'a Shape, path: &[Part]) -> (Walk<'a>, Vec<(u32, u32)>) {
    let mut current = value;
    let mut names = vec![(0, 0); path.len()];
    for (index, part) in path.iter().enumerate() {
        let dynamic = u32::from(part.is_dynamic());
        names[index] = (dynamic, dynamic);
        let name = part.name(index);
        if let Some(value_error) = current.error() {
            names[index].0 = 0;
            return (Walk::Failed([value_error].into_iter().chain(name.err()).collect()), names);
        }
        let name = match name {
            Ok(name) => name,
            Err(name_error) => return (Walk::Failed([name_error].into()), names),
        };
        let Shape::Set { a, b } = current else {
            return (Walk::NotASet(current), names);
        };
        current = match (name, a, b) {
            ("a", Some(nested), _) => nested,
            ("b", _, Some(Leaf::Integer)) => &Shape::Leaf(Leaf::Integer),
            ("b", _, Some(Leaf::IntegerThunk)) => &Shape::Leaf(Leaf::IntegerThunk),
            ("b", _, Some(Leaf::Function)) => &Shape::Leaf(Leaf::Function),
            ("b", _, Some(Leaf::Throwing)) => &Shape::Leaf(Leaf::Throwing),
            ("b", _, Some(Leaf::InfiniteRecursion)) => &Shape::Leaf(Leaf::InfiniteRecursion),
            _ => return (Walk::Missing(name), names),
        };
    }
    (Walk::Found(current), names)
}

//VC: `x.p`, or `x.p or d` when default_text is given
fn select_oracle(value: &Shape, path: &[Part], default_text: Option<&str>) -> Allowed {
    let (end, names) = walk(value, path);
    let outcomes = match (end, default_text) {
        (Walk::Found(found), _) => [found.text()].into(),
        (Walk::Failed(errors), _) => errors,
        (Walk::Missing(_) | Walk::NotASet(_), Some(text)) => [text.to_string()].into(),
        (Walk::Missing(name), None) => [format!("!attribute '{name}' missing")].into(),
        (Walk::NotASet(Shape::Leaf(Leaf::Function)), None) => ["!expected a set but found a function".to_string()].into(),
        (Walk::NotASet(_), None) => ["!expected a set but found an integer".to_string()].into(),
    };
    Allowed { outcomes, names }
}

//VC: `x ? p`; the last value is not needed, only its presence
fn has_attr_oracle(value: &Shape, path: &[Part]) -> Allowed {
    let (end, names) = walk(value, path);
    let outcomes = match end {
        Walk::Found(_) => ["true".to_string()].into(),
        Walk::Missing(_) | Walk::NotASet(_) => ["false".to_string()].into(),
        Walk::Failed(errors) => errors,
    };
    Allowed { outcomes, names }
}

//VC: run the real evaluator on all four forms of this state's value and path
fn observe(value: &Shape, path: &[Part]) -> Vec<ffi::Observation> {
    let selected = format!("x.{}", path_source(path));
    let has_attr = format!("x ? {}", path_source(path));
    let source = format!(
        "_: let x = {}; in [ ({selected}) ({selected} or {DEFAULT_VALUE}) ({selected} or (throw \"default\")) ({has_attr}) ]",
        value.source()
    );
    ffi::evaluate_forms(&source, path.len() as u32).unwrap_or_else(|error| panic!("{error}\n{source}"))
}

impl Selection {
    //VC: compare each form with the oracle, then `?` with `or` without using the oracle
    fn check_semantics(&self) -> Result<(), &'static str> {
        let observed = observe(&self.shape, &self.path);
        let rules = [
            ("SelectMatchesManual", select_oracle(&self.shape, &self.path, None)),
            ("SelectOrValueMatchesManual", select_oracle(&self.shape, &self.path, Some(DEFAULT_TEXT))),
            ("SelectOrThrowMatchesManual", select_oracle(&self.shape, &self.path, Some("!default"))),
            ("HasAttrMatchesManual", has_attr_oracle(&self.shape, &self.path)),
        ];
        for ((rule, allowed), observation) in rules.iter().zip(&observed) {
            if !allowed.outcomes.contains(&normalize(&observation.fresh)) {
                return Err(rule);
            }
        }
        if observed.iter().any(|observation| observation.fresh != observation.shared) {
            return Err("OutcomeDoesNotDependOnEarlierForms");
        }
        let [plain, or_value, or_throw, has_attr] = &observed[..] else { panic!("four forms") };
        let agrees = match has_attr.fresh.as_str() {
            "true" => or_value.fresh == plain.fresh && or_throw.fresh == plain.fresh,
            "false" => {
                plain.fresh.starts_with('!') && or_value.fresh == DEFAULT_TEXT && or_throw.fresh == "!default"
            }
            _ => [plain, or_value, or_throw].iter().all(|form| form.fresh.starts_with('!') && form.fresh != "!default"),
        };
        if agrees { Ok(()) } else { Err("HasAttrAgreesWithOr") }
    }

    //VC: lazy evaluation: a name is evaluated once if the path reaches it, and never otherwise
    fn check_names_evaluated_once(&self) -> Result<(), &'static str> {
        let allowed = select_oracle(&self.shape, &self.path, None).names;
        for (observation, rule) in observe(&self.shape, &self.path).iter().zip([
            "SelectEvaluatesNamesOnce",
            "SelectOrValueEvaluatesNamesOnce",
            "SelectOrThrowEvaluatesNamesOnce",
            "HasAttrEvaluatesNamesOnce",
        ]) {
            if observation.name_evaluations.iter().zip(&allowed).any(|(count, (least, most))| count < least || count > most) {
                return Err(rule);
            }
        }
        Ok(())
    }

    //VC: stricter than the manual: when `x ? p` raises an error, `x.p or d` raises the same one
    fn check_same_error(&self) -> Result<(), &'static str> {
        let observed = observe(&self.shape, &self.path);
        let has_attr = &observed[3].fresh;
        if has_attr.starts_with('!') && *has_attr != observed[1].fresh { Err("SameErrorAsHasAttr") } else { Ok(()) }
    }

    //VC: contract in nixexpr.hh: `attrs` is the value of the path without its last component
    fn check_final_select(&self, default: &str) -> Result<(), &'static str> {
        let source = format!("({}).{}{default}", self.shape.source(), path_source(&self.path));
        let observed = ffi::final_select(&source).unwrap_or_else(|error| panic!("{error}\n{source}"));
        let last = self.path.len() - 1;
        if self.rules == Rules::ReplDocAssertion {
            //VC: repl.cc `:doc` runs `assert(false)` after evaluating the whole expression if the name is absent
            let absent = observed.is_attrs && !observed.has_name;
            return if absent && !observed.whole.starts_with('!') { Err("AbsentNameMeansWholeExpressionThrows") } else { Ok(()) };
        }
        let mut allowed = if last == 0 {
            BTreeSet::from([self.shape.text()])
        } else {
            select_oracle(&self.shape, &self.path[..last], None).outcomes
        };
        let name = self.path[last].name(last);
        if let Err(name_error) = &name {
            allowed.insert(name_error.clone());
        }
        if !allowed.contains(&normalize(&observed.attrs)) {
            return Err("AttrsIsValueOfPathWithoutLastName");
        }
        if !observed.attrs.starts_with('!') && name != Ok(observed.name.as_str()) {
            return Err("ReturnsLastName");
        }
        Ok(())
    }
}

impl Machine for Selection {
    type Event = Event;
    type Output = ();

    fn step(&mut self, event: Event, _: &mut Vec<()>) -> Result<(), Disabled> {
        match event {
            Event::StartFrom(leaf) if self.wraps == 0 && self.path.is_empty() && !matches!(self.shape, Shape::Leaf(_)) => {
                self.shape = Shape::Leaf(leaf);
            }
            Event::WrapInSet { sibling } if self.wraps < self.limits.0 => {
                self.shape = Shape::Set { a: Some(Box::new(self.shape.clone())), b: sibling };
                self.wraps += 1;
            }
            Event::AppendPart(part) if self.path.len() < self.limits.1 => self.path.push(part),
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        if self.path.is_empty() {
            return Ok(());
        }
        match self.rules {
            Rules::Semantics => self.check_semantics(),
            Rules::NamesEvaluatedOnce => self.check_names_evaluated_once(),
            Rules::SameErrorAsHasAttr => self.check_same_error(),
            Rules::FinalSelectContract => self
                .check_final_select("")
                .and_then(|_| self.check_final_select(&format!(" or {DEFAULT_VALUE}")).map_err(|_| "ContractHoldsWithDefault")),
            Rules::ReplDocAssertion => self
                .check_final_select("")
                .and_then(|_| self.check_final_select(&format!(" or {DEFAULT_VALUE}")).map_err(|_| "ReplDocDoesNotAbort")),
        }
    }
}

impl Explore for Selection {
    fn events(&self, out: &mut Vec<Event>) {
        for leaf in [Leaf::Integer, Leaf::IntegerThunk, Leaf::Function, Leaf::Throwing, Leaf::InfiniteRecursion] {
            out.push(Event::StartFrom(leaf));
        }
        for sibling in [None, Some(Leaf::Integer), Some(Leaf::Throwing)] {
            out.push(Event::WrapInSet { sibling });
        }
        for part in [
            Part::StaticA,
            Part::StaticB,
            Part::DynamicA,
            Part::DynamicThrowing,
            Part::DynamicInteger,
            Part::DynamicWithContext,
        ] {
            out.push(Event::AppendPart(part));
        }
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let rules = match arguments.first().map(String::as_str) {
        None | Some("semantics") => Rules::Semantics,
        Some("names") => Rules::NamesEvaluatedOnce,
        Some("same-error") => Rules::SameErrorAsHasAttr,
        Some("final-select") => Rules::FinalSelectContract,
        Some("repl-doc") => Rules::ReplDocAssertion,
        Some(other) => panic!("unknown rule set {other}"),
    };
    let limit = |index: usize| arguments.get(index).and_then(|text| text.parse().ok()).unwrap_or(3);
    let init = Selection {
        shape: Shape::Set { a: None, b: None },
        path: vec![],
        wraps: 0,
        rules,
        limits: (limit(1), limit(2)),
    };
    ffi::nix_init();
    let before_last = |s: &Selection| s.path[..s.path.len().saturating_sub(1)].to_vec();
    if arguments.last().is_some_and(|last| last == "audit") {
        println!("audit {:?}", klaw::checker(init).audit().check().map_err(|error| error.to_string()));
        return;
    }
    let result = klaw::checker(init)
        .cover("found at depth 3", |s, _| s.path.len() >= 3 && matches!(walk(&s.shape, &s.path).0, Walk::Found(_)))
        .cover("found value throws", |s, _| {
            !s.path.is_empty() && matches!(walk(&s.shape, &s.path).0, Walk::Found(value) if value.error().is_some())
        })
        .cover("missing at an intermediate level", |s, _| {
            s.path.len() >= 2 && matches!(walk(&s.shape, &before_last(s)).0, Walk::Missing(_))
        })
        .cover("missing at the last level after a found one", |s, _| {
            s.path.len() >= 2
                && matches!(walk(&s.shape, &before_last(s)).0, Walk::Found(_))
                && matches!(walk(&s.shape, &s.path).0, Walk::Missing(_))
        })
        .cover("intermediate is not a set", |s, _| {
            s.path.len() >= 2 && matches!(walk(&s.shape, &s.path).0, Walk::NotASet(_))
        })
        .cover("intermediate throws", |s, _| {
            s.path.len() >= 2
                && matches!(walk(&s.shape, &s.path[..1]).0, Walk::Found(value) if value.error().is_some())
        })
        .cover("name fails after a found level", |s, _| {
            matches!(walk(&s.shape, &s.path).0, Walk::Failed(errors) if errors.len() == 1 && errors.contains("!name1"))
        })
        .cover("name and value both fail", |s, _| {
            matches!(walk(&s.shape, &s.path).0, Walk::Failed(errors) if errors.len() == 2)
        })
        .cover("failing name after a missing level", |s, _| {
            s.path.last() == Some(&Part::DynamicThrowing) && matches!(walk(&s.shape, &s.path).0, Walk::Missing(_))
        })
        .cover("name with a string context", |s, _| {
            matches!(walk(&s.shape, &s.path).0, Walk::Failed(errors) if errors.iter().any(|error| error.contains("store path")))
        })
        .check();
    match result {
        Ok(covered) => println!("PASS {rules:?} {:?}, every cover goal reached", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            if let klaw::Error::Violation(violation) = &error {
                let state = violation.replay().finish();
                println!("x = {}; path = {}", state.shape.source(), path_source(&state.path));
                println!("oracle {:#?}", select_oracle(&state.shape, &state.path, None));
                println!("nix {:#?}", observe(&state.shape, &state.path));
            }
            std::process::exit(1);
        }
    }
}
