mod oracle;
mod source;

use klaw::{Disabled, Explore, Machine};
use oracle::Oracle;
use source::{AttributeSetSource, Container, Definition};
use std::sync::OnceLock;

#[cxx::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn describe_attribute_set(source: &str) -> Result<String>;
    }
}

//VC: bounds and rule variants of one run, from the command line
#[derive(Debug, Clone)]
struct RunOptions {
    definition_limit: usize,
    name_orders: Vec<usize>,
    every_textual_order: bool,
    coherent_overrides: bool,
    print_only: bool,
}

static RUN_OPTIONS: OnceLock<RunOptions> = OnceLock::new();

//VC: the options of this run
fn run_options() -> &'static RunOptions {
    RUN_OPTIONS.get().unwrap()
}

#[derive(Clone, Debug)]
enum Event {
    Choose(Container, usize),
    Define(Definition),
}

//VC: None before the container and the symbol order are chosen
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AttributeSetModel {
    source: Option<AttributeSetSource>,
}

impl AttributeSetModel {
    //VC: the independent prediction for this state
    fn oracle(&self) -> Option<Oracle<'_>> {
        self.source.as_ref().map(|source| Oracle::new(source, run_options().coherent_overrides))
    }

    //VC: true when some goal about the predicted evaluation holds
    fn holds(&self, goal: impl Fn(&AttributeSetSource, &Oracle) -> bool) -> bool {
        self.source.as_ref().is_some_and(|source| goal(source, &self.oracle().unwrap()))
    }
}

impl Machine for AttributeSetModel {
    type Event = Event;
    type Output = ();

    fn step(&mut self, event: Event, _: &mut Vec<()>) -> Result<(), Disabled> {
        match (event, &mut self.source) {
            (Event::Choose(container, name_order), None) => {
                self.source = Some(AttributeSetSource { container, name_order, definitions: vec![] });
                Ok(())
            }
            (Event::Define(definition), Some(source)) => {
                if source.definitions.len() == run_options().definition_limit
                    || !source.accepts(&definition, run_options().every_textual_order)
                {
                    return Err(Disabled);
                }
                source.definitions.push(definition);
                Ok(())
            }
            _ => Err(Disabled),
        }
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let Some(source) = &self.source else { return Ok(()) };
        let text = source.render();
        let expected = self.oracle().unwrap().predict();
        let actual = ffi::describe_attribute_set(&text).map_err(|error| error.what().to_string());
        if actual.as_ref().is_err_and(|message| message.starts_with("STRUCTURE")) {
            return Err("BindingsContract");
        }
        if actual.as_ref().is_err_and(|message| message.starts_with("SECOND")) {
            return Err("RepeatableEvaluation");
        }
        match (&expected, &actual) {
            (Ok(expected), Ok(actual)) => {
                let normalized = oracle::normalize_errors(actual);
                if *expected == normalized {
                    return Ok(());
                }
                if oracle::without_lines(expected) == oracle::without_lines(&normalized) {
                    return Err("PositionsMatchManual");
                }
                Err("ValuesMatchManual")
            }
            (Err(kind), Err(message)) if oracle::error_kind(message) == *kind => Ok(()),
            _ => Err("SameOutcomeKind"),
        }
    }
}

impl Explore for AttributeSetModel {
    fn events(&self, out: &mut Vec<Event>) {
        if self.source.is_none() {
            for name_order in &run_options().name_orders {
                for container in [Container::Plain, Container::Recursive, Container::LetIn] {
                    out.push(Event::Choose(container, *name_order));
                }
            }
        } else {
            out.extend(source::alphabet().into_iter().map(Event::Define));
        }
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: value of a --name=value argument
fn argument(name: &str) -> Option<String> {
    let prefix = format!("--{name}=");
    std::env::args().find_map(|given| given.strip_prefix(&prefix).map(str::to_string))
}

//VC: true when --name was given
fn flag(name: &str) -> bool {
    std::env::args().any(|given| given == format!("--{name}"))
}

fn main() {
    let options = RunOptions {
        definition_limit: argument("depth").map_or(3, |text| text.parse().unwrap()),
        name_orders: match argument("orders") {
            Some(text) => text.split(',').map(|order| order.parse().unwrap()).collect(),
            None => (0..24).collect(),
        },
        every_textual_order: flag("every-textual-order"),
        coherent_overrides: flag("coherent-overrides"),
        print_only: flag("print-only"),
    };
    println!("{options:?}");
    let print_only = options.print_only;
    let audit = flag("audit");
    RUN_OPTIONS.set(options).unwrap();
    ffi::nix_init();
    if print_only {
        for definition in source::alphabet() {
            let source =
                AttributeSetSource { container: Container::Recursive, name_order: 9, definitions: vec![definition] };
            println!("{}\n  oracle {:?}\n  nix    {:?}\n", source.render(), Oracle::new(&source, false).predict(),
                ffi::describe_attribute_set(&source.render()).map_err(|error| error.what().to_string()));
        }
        return;
    }
    let mut checker = klaw::checker(AttributeSetModel { source: None })
        .cover("rec: __overrides replaces an attribute", |s, _| s.holds(|_, o| !o.replaced_names().is_empty()))
        .cover("rec: __overrides adds an attribute", |s, _| s.holds(|_, o| !o.added_names().is_empty()))
        .cover("rec: __overrides replaces an inherited attribute", |s, _| s.holds(|a, o| {
            o.replaced_names().iter().any(|name| a.definitions.iter().any(|d| matches!(d, Definition::Inherit(n) if n.contains(name))))
        }))
        .cover("rec: __overrides replaces an inherit-from source", |s, _| s.holds(|a, o| {
            o.replaced_names().contains(&source::Name::Source)
                && a.definitions.iter().any(|d| matches!(d, Definition::InheritFrom(source::Expression::Reference(_), n) if !n.contains(&source::Name::Overrides)))
        }))
        .cover("dynamic name collides with an attribute added by __overrides", |s, _| s.holds(|_, o| {
            o.predict() == Err("dynamic attribute already defined")
                && o.dynamic_collision().is_some_and(|name| o.added_names().contains(&name))
        }))
        .cover("dynamic name collides with a static attribute", |s, _| s.holds(|a, o| {
            o.dynamic_collision().is_some_and(|name| a.declares(name))
        }))
        .cover("dynamic name collides with another dynamic name", |s, _| s.holds(|a, o| {
            o.dynamic_collision().is_some_and(|name| !a.declares(name) && !o.added_names().contains(&name))
        }))
        .cover("set with only null names", |s, _| s.holds(|a, o| {
            !a.definitions.is_empty() && o.predict() == Ok("2;".into())
        }))
        .cover("two dynamic attributes added to a static one", |s, _| s.holds(|a, o| {
            o.predict().is_ok() && a.dynamic_count() >= 2 && a.definitions.len() > a.dynamic_count()
        }))
        .cover("dynamic name read from an overridden rec attribute", |s, _| s.holds(|a, o| {
            o.predict().is_ok() && o.replaced_names().contains(&source::Name::DynamicName)
                && a.definitions.iter().any(|d| matches!(d, Definition::Dynamic(source::Expression::Reference(source::Name::DynamicName), _)))
        }))
        .cover("dynamic attribute whose symbol sorts before a static one", |s, _| s.holds(|a, o| {
            o.predict().is_ok() && a.name_order == 9 && a.declares(source::Name::B)
                && a.definitions.iter().any(|d| matches!(d, Definition::Dynamic(source::Expression::Text(source::Name::A), _)))
        }))
        .cover("dynamic attribute in a set that __overrides extended", |s, _| s.holds(|a, o| {
            o.predict().is_ok() && !o.added_names().is_empty() && a.dynamic_count() >= 1
        }))
        .cover("undefined variable", |s, _| s.holds(|_, o| o.predict() == Err("undefined variable")))
        .cover("duplicate static attribute", |s, _| s.holds(|_, o| o.predict() == Err("attribute already defined")))
        .cover("dynamic name is not a string", |s, _| s.holds(|_, o| o.predict() == Err("expected a string")))
        .cover("__overrides is not a set", |s, _| s.holds(|_, o| o.predict() == Err("expected a set")))
        .cover("infinite recursion inside one attribute", |s, _| s.holds(|_, o| {
            o.predict().is_ok_and(|text| text.contains("!infinite recursion"))
        }));
    if audit {
        checker = checker.audit();
    }
    match checker.check() {
        Ok(covered) => {
            println!("PASS {:?}", covered.stats);
            for witness in &covered.witnesses {
                let last = witness.path.replay().finish();
                println!("  covered: {} by {:?}", witness.name, last.source.unwrap().definitions);
            }
        }
        Err(error) => {
            println!("FAIL {error}");
            if let Some(violation) = error.violation() {
                let source = violation.replay().finish().source.unwrap();
                println!("{}", source.render());
                println!("oracle {:?}", Oracle::new(&source, run_options().coherent_overrides).predict());
                println!("nix    {:?}", ffi::describe_attribute_set(&source.render()).map_err(|e| e.what().to_string()));
            }
            std::process::exit(1);
        }
    }
}
