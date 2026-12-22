mod hashing;
mod models;
mod oracle;

use klaw::{Disabled, Explore, Machine};
use models::{Model, Setting};
use oracle::{ALL_FEATURES, DEVIATIONS, Deviation, Instantiated, Oracle, Problem, Value, world};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

#[cxx::bridge]
pub mod ffi {
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct NamedText {
        name: String,
        text: String,
        context: String,
    }
    #[derive(Clone, Debug, Default)]
    struct Instantiation {
        error: String,
        derivation_path: String,
        aterm: String,
        inputs: Vec<String>,
        environment: Vec<NamedText>,
        is_structured: bool,
        structured: String,
        results: Vec<NamedText>,
        reads_back: bool,
        read_back_error: String,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init(scratch: &str, store: &str);
        fn instantiate(source: &str, features: u8, read_only: bool) -> Instantiation;
        fn check_boolean(source: &str, features: u8) -> String;
        fn signal_in_child(source: &str, features: u8) -> i32;
    }
}

static TOLERATED: OnceLock<BTreeSet<Deviation>> = OnceLock::new();
static STORE_PREFIX: &str = "/nix/store/";

//VC: one choice per setting of the model; 0 means the attribute is absent
#[derive(Clone)]
struct Assignment {
    model: &'static Model,
    choices: Vec<u8>,
}

impl PartialEq for Assignment {
    fn eq(&self, other: &Self) -> bool {
        self.choices == other.choices
    }
}
impl Eq for Assignment {}
impl Hash for Assignment {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        self.choices.hash(hasher);
    }
}
impl std::fmt::Debug for Assignment {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "features {} : {}", self.features(), braces(&self.rendered()))
    }
}

//VC: attribute set source text
fn braces(attributes: &[String]) -> String {
    format!("{{ {} }}", attributes.join(" "))
}

//VC: every expression can refer to the fixed dependencies
fn with_dependencies(body: &str) -> String {
    let mut prefix = String::from("let ");
    for dependency in oracle::DEPENDENCIES {
        let attributes: Vec<String> = oracle::World::dependency_attributes(dependency)
            .iter()
            .map(|(name, value)| format!("{name} = {};", value.render()))
            .collect();
        prefix += &format!("{} = derivation {}; ", dependency.name(), braces(&attributes));
    }
    format!("{prefix} in {body}")
}

impl Assignment {
    fn attributes(&self) -> BTreeMap<&'static str, Value> {
        let mut attributes: BTreeMap<_, _> = self.model.fixed.iter().cloned().collect();
        for (setting, choice) in self.model.settings.iter().zip(&self.choices) {
            if let Setting::Attribute(name, values) = setting {
                if *choice > 0 {
                    attributes.insert(name, values[*choice as usize - 1].clone());
                }
            }
            if let Setting::Removed(name) = setting {
                if *choice > 0 {
                    attributes.remove(name);
                }
            }
        }
        attributes
    }

    //VC: features are all on unless the model has a setting for them
    fn features(&self) -> u8 {
        for (setting, choice) in self.model.settings.iter().zip(&self.choices) {
            if let Setting::Features(masks) = setting {
                if *choice > 0 {
                    return masks[*choice as usize - 1];
                }
            }
        }
        ALL_FEATURES
    }

    fn rendered(&self) -> Vec<String> {
        self.attributes().iter().map(|(name, value)| format!("{name} = {};", value.render())).collect()
    }

    fn expected(&self) -> Result<Instantiated, BTreeSet<Problem>> {
        Oracle { world: world(), tolerated: TOLERATED.get().unwrap() }.instantiate(&self.attributes(), self.features())
    }

    fn source(&self) -> String {
        with_dependencies(&format!("derivationStrict {}", braces(&self.rendered())))
    }
}

//VC: which documented problem an error message reports
fn problem_of(message: &str) -> Option<Problem> {
    let table = [
        ("RAW EXCEPTION", Problem::RawException),
        ("required attribute 'builder' missing", Problem::MissingBuilder),
        ("required attribute 'system' missing", Problem::MissingSystem),
        ("is not allowed to refer to a store path", Problem::ContextNotAllowed),
        ("for 'outputHashMode' attribute", Problem::BadHashMode),
        ("experimental Nix feature", Problem::MissingFeature),
        ("invalid derivation output name 'drvPath'", Problem::BadOutputName),
        ("is not a valid store path: name", Problem::BadOutputName),
        ("duplicate derivation output", Problem::DuplicateOutput),
        ("empty set of outputs", Problem::NoOutputs),
        ("multiple outputs are not supported in fixed-output", Problem::FixedNeedsOnlyOut),
        ("cannot be both content-addressed and impure", Problem::ContentAddressedAndImpure),
        ("derivation names are allowed to end in", Problem::BadDerivationSuffix),
        ("empty hash requires explicit hash algorithm", Problem::BadHash),
        ("should have type", Problem::BadHash),
        ("does not include a type", Problem::BadHash),
        ("has wrong length", Problem::BadHash),
        ("Git file ingestion must use", Problem::UnsupportedHashForMethod),
        ("environment variable named '__json'", Problem::ReservedKey),
        ("cannot coerce", Problem::WrongType),
        ("expected a ", Problem::WrongType),
    ];
    table.iter().find(|(text, _)| message.contains(text)).map(|(_, problem)| *problem)
}

impl Machine for Assignment {
    type Event = (usize, u8);
    type Output = ();

    fn step(&mut self, (setting, choice): (usize, u8), _: &mut Vec<()>) -> Result<(), Disabled> {
        self.choices[setting] = choice;
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let source = self.source();
        let features = self.features();
        let expected = self.expected();
        if let Err(problems) = &expected {
            if problems.contains(&Problem::ProcessAborts) {
                //VC: other problems found first may prevent the abort
                let aborted = ffi::signal_in_child(&source, features) == 6;
                return if aborted || problems.len() > 1 { Ok(()) } else { Err("KnownAbortStillHappens") };
            }
            //VC: this one kills the process, so try it in a child first
            let hashes_text = self.attributes().get("outputHashMode") == Some(&Value::Text("text"));
            if hashes_text && problems.contains(&Problem::UnsupportedHashForMethod) && ffi::signal_in_child(&source, features) != 0 {
                return Err("EvaluatorDoesNotAbort");
            }
        }
        let actual = ffi::instantiate(&source, features, false);
        match (&expected, actual.error.is_empty()) {
            (Ok(_), false) => return Err("LegalAttributesAreAccepted"),
            (Err(_), true) => return Err("IllegalAttributesAreRejected"),
            (Err(problems), false) => {
                let named = problem_of(&actual.error).is_some_and(|problem| problems.contains(&problem));
                return if named { Ok(()) } else { Err("ErrorNamesARealProblem") };
            }
            (Ok(_), true) => {}
        }
        let expected = expected.unwrap();
        compare(&expected, &actual)?;

        //VC: the same set written in reverse, and as the union of two sets
        let mut rendered = self.rendered();
        rendered.reverse();
        let reversed = ffi::instantiate(
            &with_dependencies(&format!("derivationStrict {}", braces(&rendered))),
            features,
            false,
        );
        let (odd, even): (Vec<_>, Vec<_>) = rendered.iter().cloned().enumerate().partition(|(index, _)| index % 2 == 1);
        let halves = [odd, even].map(|half| braces(&half.into_iter().map(|(_, text)| text).collect::<Vec<_>>()));
        let layered = ffi::instantiate(
            &with_dependencies(&format!("derivationStrict ({} // {})", halves[0], halves[1])),
            features,
            false,
        );
        if reversed.derivation_path != expected.path || layered.derivation_path != expected.path {
            return Err("AttributeOrderDoesNotMatter");
        }

        //VC: derivation-deep contexts are documented in the source as unsupported in read-only mode
        if !source.contains(".drvPath") {
            let read_only = ffi::instantiate(&source, features, true);
            if read_only.derivation_path != expected.path || read_only.results != actual.results {
                return Err("ReadOnlyGivesTheSamePaths");
            }
        }

        if self.model.checks_wrapper {
            let check = ffi::check_boolean(&with_dependencies(&format!("let {WRAPPER_CHECK} in check {}", braces(&self.rendered()))), features);
            if check != "true" {
                return Err("WrapperSelectsEachOutput");
            }
        }
        Ok(())
    }
}

//VC: derivations.md: each output is an attribute, the first of `outputs` is the default
const WRAPPER_CHECK: &str = "check = attributes: let strict = derivationStrict attributes; wrapped = derivation attributes; \
    names = attributes.outputs or [ \"out\" ]; first = builtins.head names; context = builtins.getContext; in \
    wrapped.type == \"derivation\" && wrapped.drvPath == strict.drvPath && context wrapped.drvPath == context strict.drvPath && \
    wrapped.outPath == strict.${first} && wrapped.outputName == first && map (output: output.outputName) wrapped.all == names && \
    builtins.all (name: wrapped.${name}.outPath == strict.${name} && context wrapped.${name}.outPath == context strict.${name} \
    && wrapped.${name}.outputName == name && wrapped.${name}.drvPath == strict.drvPath) names;";

//VC: compare a successful instantiation with the oracle, most specific rule first
fn compare(expected: &Instantiated, actual: &ffi::Instantiation) -> Result<(), &'static str> {
    let derivation = &expected.derivation;
    let mut inputs: BTreeSet<String> = derivation.sources.clone();
    for (path, outputs) in &derivation.derivations {
        inputs.extend(outputs.iter().map(|output| format!("{path}^{output}")));
    }
    if actual.inputs.len() != inputs.len() || actual.inputs.iter().any(|input| !inputs.contains(input)) {
        return Err("InputsAreExactlyTheContext");
    }
    let environment: BTreeMap<&str, &str> =
        actual.environment.iter().map(|entry| (entry.name.as_str(), entry.text.as_str())).collect();
    if environment != derivation.environment.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect() {
        return Err("EnvironmentIsAsDocumented");
    }
    if derivation.structured.as_deref() != actual.is_structured.then_some(actual.structured.as_str()) {
        return Err("StructuredAttributesKeepEveryValue");
    }
    if derivation.encode(&derivation.derivations) != actual.aterm {
        return Err("DerivationMatchesSpecification");
    }
    if expected.path != actual.derivation_path {
        return Err("DerivationPathMatchesSpecification");
    }
    let base = expected.path.strip_prefix(STORE_PREFIX).unwrap();
    let mut results: BTreeMap<&str, (String, String)> = expected
        .output_texts
        .iter()
        .map(|(output, text)| (output.as_str(), (text.clone(), format!("!{output}!{base};"))))
        .collect();
    results.insert("drvPath", (expected.path.clone(), format!("={base};")));
    if results
        != actual.results.iter().map(|entry| (entry.name.as_str(), (entry.text.clone(), entry.context.clone()))).collect()
    {
        return Err("ResultHasEveryOutputWithItsContext");
    }
    if !actual.reads_back {
        return Err("StoredDerivationReadsBack");
    }
    Ok(())
}

impl Explore for Assignment {
    //VC: settings are chosen in ascending order, so each assignment is reached once
    fn events(&self, out: &mut Vec<(usize, u8)>) {
        if self.choices.iter().filter(|choice| **choice > 0).count() >= self.model.limit {
            return;
        }
        let next = self.choices.iter().rposition(|choice| *choice > 0).map_or(0, |last| last + 1);
        for (index, setting) in self.model.settings.iter().enumerate().skip(next) {
            out.extend((1..=setting.size()).map(|choice| (index, choice)));
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: run one model with a set of tolerated deviations; true when it passed
fn run(model: &'static Model) -> bool {
    let started = std::time::Instant::now();
    let initial = Assignment { model, choices: vec![0; model.settings.len()] };
    let is = |attribute: &'static str, value: Value| move |state: &Assignment| state.attributes().get(attribute) == Some(&value);
    let yes = Value::Boolean(true);
    let structured = is("__structuredAttrs", yes.clone());
    let mut checker = klaw::checker(initial)
        .cover("accepted", |state: &Assignment, _: bool| state.expected().is_ok())
        .cover("rejected", |state: &Assignment, _: bool| state.expected().is_err());
    if model.has("__structuredAttrs") {
        checker = checker.cover("accepted with structured attributes", move |state: &Assignment, _: bool| {
            structured(state) && state.expected().is_ok()
        });
    }
    for (name, goal) in models::goals(model) {
        checker = checker.cover(name, move |state: &Assignment, _: bool| goal(&state.attributes(), &state.expected()));
    }
    match checker.check() {
        Ok(covered) => {
            println!("PASS {} {:?} goals reached: {} in {:?}", model.name, covered.stats, covered.witnesses.len(), started.elapsed());
            true
        }
        Err(error) => {
            println!("FAIL {} rule: {:?} in {:?}", model.name, error.rule(), started.elapsed());
            match error.violation() {
                Some(violation) => explain(&violation.trace.replay().finish()),
                None => println!("{error}"),
            }
            false
        }
    }
}

//VC: print one counterexample with both sides
fn explain(state: &Assignment) {
    println!("  input: {state:?}");
    let expected = state.expected();
    match &expected {
        Ok(expected) => println!("  expected: {}\n            {}", expected.path, expected.derivation.encode(&expected.derivation.derivations)),
        Err(problems) => println!("  expected error: {problems:?}"),
    }
    let signal = ffi::signal_in_child(&state.source(), state.features());
    if signal != 0 {
        println!("  actual:   killed by signal {signal}");
        return;
    }
    let actual = ffi::instantiate(&state.source(), state.features(), false);
    if actual.error.is_empty() {
        println!("  actual:   {}\n            {}\n            read back: {} {}", actual.derivation_path, actual.aterm, actual.reads_back, actual.read_back_error);
    } else {
        println!("  actual error: {}", actual.error);
    }
}

//VC: usage: nixklaw [MODEL|all] [--strict DEVIATION|all]
//VC: without --strict, the differences listed in oracle::Deviation are expected to be exactly as described there
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let strict = arguments.iter().position(|argument| argument == "--strict").map(|index| arguments[index + 1].clone());
    let tolerated = DEVIATIONS
        .into_iter()
        .filter(|deviation| strict.as_ref().is_none_or(|name| name != "all" && *name != format!("{deviation:?}")))
        .collect();
    TOLERATED.set(tolerated).unwrap();

    //VC: one process per model, because each needs its own store
    let wanted = arguments.first().filter(|name| !name.starts_with("--")).map_or("all", |name| name.as_str());
    if wanted == "all" {
        let mut passed = true;
        for model in models::models() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            passed &= child.arg(model.name).args(&arguments).status().unwrap().success();
        }
        std::process::exit(if passed { 0 } else { 1 });
    }
    let model = models::models().iter().find(|model| model.name == wanted).expect("unknown model");
    std::fs::create_dir_all("/dev/shm/nixklaw-derivation-source").unwrap();
    std::fs::write(oracle::SOURCE_FILE, "copied\n").unwrap();
    let scratch = format!("/dev/shm/nixklaw-derivation-{}", std::process::id());
    std::fs::create_dir_all(&scratch).unwrap();
    //VC: the in-memory store keeps no references of derivations, so closures need a real store
    let store = if model.uses_real_store { format!("local?root={scratch}/store") } else { "dummy://?read-only=false".into() };
    ffi::nix_init(&scratch, &store);
    let passed = run(model);
    std::process::Command::new("chmod").args(["-R", "u+w", &scratch]).status().unwrap();
    std::fs::remove_dir_all(&scratch).unwrap();
    std::process::exit(if passed { 0 } else { 1 });
}
