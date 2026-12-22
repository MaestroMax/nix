//VC: The small finite worlds that are searched completely.
use crate::oracle::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

pub enum Setting {
    //VC: absent, or one of these values
    Attribute(&'static str, Vec<Value>),
    //VC: present as in `fixed`, or removed
    Removed(&'static str),
    //VC: all features, or one of these masks
    Features(Vec<u8>),
}

impl Setting {
    pub fn size(&self) -> u8 {
        match self {
            Setting::Attribute(_, values) => values.len() as u8,
            Setting::Removed(_) => 1,
            Setting::Features(masks) => masks.len() as u8,
        }
    }
}

pub struct Model {
    pub name: &'static str,
    pub fixed: Vec<(&'static str, Value)>,
    pub settings: Vec<Setting>,
    //VC: how many settings may differ from the default at once
    pub limit: usize,
    pub checks_wrapper: bool,
    pub uses_real_store: bool,
}

impl Model {
    pub fn has(&self, wanted: &str) -> bool {
        self.settings.iter().any(|setting| matches!(setting, Setting::Attribute(name, _) if *name == wanted))
    }
}

fn texts(values: &[&'static str]) -> Vec<Value> {
    values.iter().map(|text| Value::Text(text)).collect()
}

fn text_list(values: &[&'static str]) -> Value {
    Value::List(texts(values))
}

fn basics() -> Vec<(&'static str, Value)> {
    vec![("name", Value::Text("x")), ("system", Value::Text("s")), ("builder", Value::Text("/b"))]
}

fn yes_or_no() -> Vec<Value> {
    vec![Value::Boolean(true), Value::Boolean(false)]
}

//VC: outputs and hashes
fn outputs_model() -> Model {
    let mut algorithms = texts(&["sha256", "sha512", "md4"]);
    algorithms.push(Value::Null);
    let mut modes = texts(&["flat", "recursive", "nar", "text", "git", "bogus"]);
    modes.push(Value::Null);
    let mut hashes = texts(&[SRI_SHA256, SRI_SHA512, SHA256_OF_NOTHING, "", "nonsense"]);
    hashes.push(Value::Null);
    Model {
        name: "outputs",
        fixed: basics(),
        settings: vec![
            Setting::Features(vec![0]),
            Setting::Attribute("__structuredAttrs", vec![Value::Boolean(true)]),
            Setting::Attribute("name", texts(&["x.drv"])),
            Setting::Attribute("__contentAddressed", yes_or_no()),
            Setting::Attribute("__impure", yes_or_no()),
            Setting::Attribute("outputHash", hashes),
            Setting::Attribute("outputHashAlgo", algorithms),
            Setting::Attribute("outputHashMode", modes),
            Setting::Attribute(
                "outputs",
                vec![
                    text_list(&["out"]),
                    text_list(&["out", "dev"]),
                    text_list(&["dev", "out"]),
                    text_list(&["lib"]),
                    text_list(&["drv"]),
                    text_list(&[]),
                    text_list(&["out", "out"]),
                    text_list(&["out", "drvPath"]),
                    text_list(&["a/b"]),
                    text_list(&[""]),
                    text_list(&["__json"]),
                ],
            ),
        ],
        limit: 6,
        checks_wrapper: true,
        uses_real_store: false,
    }
}

//VC: string contexts and inputs
fn context_model() -> Model {
    let kinds = || {
        vec![
            Value::Output(Dependency::InputAddressed, "out"),
            Value::Output(Dependency::InputAddressed, "dev"),
            Value::Output(Dependency::Fixed, "out"),
            Value::Output(Dependency::Floating, "out"),
            Value::DeepPath(Dependency::InputAddressed),
            Value::DeepPath(Dependency::Top),
            Value::PlainDerivationPath(Dependency::InputAddressed),
            Value::Discarded(Dependency::InputAddressed),
            Value::WrittenFile,
            Value::CopiedFile,
            Value::Whole(Dependency::Top),
            Value::ToString(Box::new(Value::Output(Dependency::InputAddressed, "dev"))),
        ]
    };
    let in_a_list = |value| Value::List(vec![Value::Text("x"), value]);
    let nested = |value| Value::Attributes(vec![("inner", Value::List(vec![value]))]);
    Model {
        name: "context",
        fixed: basics(),
        settings: vec![
            Setting::Attribute("__structuredAttrs", vec![Value::Boolean(true)]),
            //VC: strings only: a structured builder that is not a string is covered by the values model
            Setting::Attribute("builder", kinds().into_iter().take(9).collect()),
            Setting::Attribute("args", kinds().into_iter().map(in_a_list).collect()),
            Setting::Attribute("plain", kinds()),
            Setting::Attribute(
                "nested",
                kinds().into_iter().take(4).map(nested).chain(kinds().into_iter().map(in_a_list)).collect(),
            ),
            Setting::Attribute(
                "system",
                vec![Value::Tagged("s", Dependency::InputAddressed), Value::Tagged("s", Dependency::Floating)],
            ),
            Setting::Attribute("outputHash", vec![Value::Text(SRI_SHA256), Value::Tagged(SRI_SHA256, Dependency::Top)]),
            Setting::Attribute(
                "outputs",
                vec![text_list(&["out", "dev"]), Value::List(vec![Value::Tagged("out", Dependency::InputAddressed)])],
            ),
        ],
        limit: 4,
        checks_wrapper: false,
        uses_real_store: true,
    }
}

//VC: nulls, conversions and structured attributes
fn values_model() -> Model {
    let switches = || vec![Value::Boolean(true), Value::Boolean(false), Value::Null];
    let ordinary = vec![
        Value::Null,
        Value::Text(""),
        Value::Text("s"),
        Value::Text("a\"b\\c\nd é"),
        Value::BrokenText,
        Value::Integer(-7),
        Value::Float("1.5", "1.500000", Some("1.5")),
        Value::Float("1.0e308 * 10.0", "inf", None),
        Value::Boolean(true),
        Value::Boolean(false),
        Value::List(vec![]),
        Value::List(vec![Value::Null, Value::Text("a")]),
        Value::List(vec![Value::Integer(1), Value::Boolean(true), Value::List(vec![Value::Text("b"), Value::Text("c")])]),
        Value::Attributes(vec![]),
        Value::Attributes(vec![("z", Value::Null), ("y", Value::Attributes(vec![("w", Value::Integer(2))]))]),
        Value::Attributes(vec![("other", Value::Integer(1)), ("outPath", Value::Text("chosen"))]),
        Value::ToString(Box::new(Value::Text("text"))),
    ];
    Model {
        name: "values",
        fixed: basics(),
        settings: vec![
            Setting::Attribute("__ignoreNulls", switches()),
            Setting::Attribute("__structuredAttrs", switches()),
            Setting::Attribute("plain", ordinary),
            Setting::Attribute("other", vec![Value::Null, Value::Text("s"), Value::List(vec![Value::Null])]),
            Setting::Attribute(
                "args",
                vec![
                    Value::Null,
                    Value::List(vec![]),
                    Value::List(vec![Value::Null, Value::Integer(3), Value::Boolean(true), Value::Text("a\"b")]),
                    Value::List(vec![Value::Attributes(vec![])]),
                ],
            ),
            Setting::Attribute("outputs", vec![Value::Null, text_list(&["dev", "out"])]),
            //VC: named like an output, so the output path must win
            Setting::Attribute("out", texts(&["mine"])),
            Setting::Attribute(
                "builder",
                vec![Value::Null, Value::Text(""), Value::Integer(5), Value::CopiedFile, Value::Text("/b\"\\")],
            ),
            Setting::Removed("builder"),
            Setting::Attribute("system", vec![Value::Null, Value::Integer(5), Value::Text("a\"b"), Value::Text("a\nb")]),
            Setting::Removed("system"),
            Setting::Attribute("__json", texts(&["{\"b\": 1}"])),
            Setting::Attribute("__contentAddressed", vec![Value::Null, Value::Text("true")]),
        ],
        limit: 5,
        checks_wrapper: false,
        uses_real_store: false,
    }
}

//VC: the three worlds
pub fn models() -> &'static [Model] {
    static MODELS: OnceLock<Vec<Model>> = OnceLock::new();
    MODELS.get_or_init(|| vec![outputs_model(), context_model(), values_model()])
}

type Attributes = BTreeMap<&'static str, Value>;
type Expected = Result<Instantiated, BTreeSet<Problem>>;
type Goal = Box<dyn Fn(&Attributes, &Expected) -> bool + Sync>;

//VC: tricky branches that must be reached, or a pass means little
pub fn goals(model: &Model) -> Vec<(&'static str, Goal)> {
    let only = |problem: Problem| -> Goal {
        Box::new(move |_, expected| matches!(expected, Err(problems) if problems.len() == 1 && problems.contains(&problem)))
    };
    let address = |wanted: fn(&Address) -> bool| -> Goal {
        Box::new(move |_, expected| matches!(expected, Ok(done) if done.derivation.outputs.values().all(wanted)))
    };
    match model.name {
        "outputs" => vec![
            ("input-addressed", address(|a| matches!(a, Address::Path(_)))),
            ("fixed flat", address(|a| matches!(a, Address::Fixed { method: "flat", .. }))),
            ("fixed nar", address(|a| matches!(a, Address::Fixed { method: "nar", .. }))),
            ("fixed nar sha512", address(|a| matches!(a, Address::Fixed { method: "nar", algorithm: "sha512", .. }))),
            ("fixed text", address(|a| matches!(a, Address::Fixed { method: "text", .. }))),
            ("fixed git", address(|a| matches!(a, Address::Fixed { method: "git", .. }))),
            ("floating", address(|a| matches!(a, Address::Floating { .. }))),
            ("impure", address(|a| matches!(a, Address::Impure { .. }))),
            ("name ends in .drv and is legal", Box::new(|a, e| a["name"] == Value::Text("x.drv") && e.is_ok())),
            ("only a bad mode", only(Problem::BadHashMode)),
            ("only a bad hash", only(Problem::BadHash)),
            ("only a missing feature", only(Problem::MissingFeature)),
            ("only a bad output name", only(Problem::BadOutputName)),
            ("only a duplicate output", only(Problem::DuplicateOutput)),
            ("only no outputs", only(Problem::NoOutputs)),
            ("only a fixed output that is not out", only(Problem::FixedNeedsOnlyOut)),
            ("only content-addressed and impure", only(Problem::ContentAddressedAndImpure)),
            ("only a bad .drv name", only(Problem::BadDerivationSuffix)),
            ("only git with sha512", only(Problem::UnsupportedHashForMethod)),
            ("only the reserved key", only(Problem::ReservedKey)),
        ],
        "context" => vec![
            ("deferred output", address(|a| matches!(a, Address::Deferred))),
            ("closure of two derivations", Box::new(|_, e| matches!(e, Ok(done) if done.derivation.derivations.len() == 2))),
            ("two outputs of one input", Box::new(|a, e| {
                matches!(e, Ok(done) if done.derivation.derivations.values().any(|outputs| outputs.len() == 2))
                    && !a.values().any(|value| matches!(value, Value::DeepPath(_)))
            })),
            ("discarded context gives no input", Box::new(|a, e| {
                a.get("plain") == Some(&Value::Discarded(Dependency::InputAddressed))
                    && matches!(e, Ok(done) if done.derivation.derivations.is_empty() && done.derivation.sources.is_empty())
            })),
            ("fixed derivation with inputs", Box::new(|a, e| {
                a.contains_key("outputHash") && matches!(e, Ok(done) if !done.derivation.derivations.is_empty())
            })),
            ("only a context where none is allowed", only(Problem::ContextNotAllowed)),
        ],
        _ => vec![
            ("null dropped", Box::new(|a, e| {
                a.get("__ignoreNulls") == Some(&Value::Boolean(true)) && a.get("plain") == Some(&Value::Null) && e.is_ok()
            })),
            ("null kept in JSON", Box::new(|a, e| {
                a.get("plain") == Some(&Value::Null)
                    && matches!(e, Ok(done) if done.derivation.structured.as_ref().is_some_and(|json| json.contains("\"plain\":null")))
            })),
            ("legacy __json", Box::new(|a, e| a.contains_key("__json") && e.is_ok())),
            ("attribute named like an output", Box::new(|a, e| a.contains_key("out") && e.is_ok())),
            ("only a missing builder", only(Problem::MissingBuilder)),
            ("only a missing system", only(Problem::MissingSystem)),
            ("only a wrong type", only(Problem::WrongType)),
        ],
    }
}
