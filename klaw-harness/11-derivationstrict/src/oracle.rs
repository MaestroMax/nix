//VC: What `derivationStrict` must do according to doc/manual/source, independent of the C++.
use crate::hashing::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

pub const SOURCE_FILE: &str = "/dev/shm/nixklaw-derivation-source/file.txt";
pub const SHA256_OF_NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
pub const SHA512_OF_NOTHING: &str = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";
pub const SHA1_OF_NOTHING: &str = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
pub const SRI_SHA256: &str = "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
pub const SRI_SHA512: &str =
    "sha512-z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg==";

pub const CONTENT_ADDRESSED: u8 = 1;
pub const IMPURE: u8 = 2;
pub const DYNAMIC: u8 = 4;
pub const GIT_HASHING: u8 = 8;
pub const ALL_FEATURES: u8 = 15;

//VC: the fixed dependencies a string context can point to
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dependency {
    InputAddressed,
    Fixed,
    Floating,
    //VC: depends on InputAddressed, so its closure has two derivations
    Top,
}
pub const DEPENDENCIES: [Dependency; 4] =
    [Dependency::InputAddressed, Dependency::Fixed, Dependency::Floating, Dependency::Top];

impl Dependency {
    pub fn name(self) -> &'static str {
        match self {
            Dependency::InputAddressed => "dependency",
            Dependency::Fixed => "fixed",
            Dependency::Floating => "floating",
            Dependency::Top => "top",
        }
    }
}

//VC: a Nix value that can be written as source text and whose meaning the manual defines
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    //VC: source text, text in the environment, text in JSON (None when JSON has no such number)
    Float(&'static str, &'static str, Option<&'static str>),
    Text(&'static str),
    //VC: one byte that is not valid UTF-8
    BrokenText,
    List(Vec<Value>),
    Attributes(Vec<(&'static str, Value)>),
    Output(Dependency, &'static str),
    //VC: a text that carries the context of an output without containing its path
    Tagged(&'static str, Dependency),
    Whole(Dependency),
    DeepPath(Dependency),
    PlainDerivationPath(Dependency),
    Discarded(Dependency),
    WrittenFile,
    CopiedFile,
    ToString(Box<Value>),
}

impl Value {
    //VC: Nix source text
    pub fn render(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Boolean(value) => value.to_string(),
            Value::Integer(value) => value.to_string(),
            Value::Float(source, ..) => format!("({source})"),
            Value::Text(text) => {
                format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
            }
            Value::BrokenText => "(builtins.substring 0 1 \"é\")".into(),
            Value::List(items) => {
                format!("[ {} ]", items.iter().map(Value::render).collect::<Vec<_>>().join(" "))
            }
            Value::Attributes(members) => format!(
                "{{ {} }}",
                members.iter().map(|(name, value)| format!("{name} = {}; ", value.render())).collect::<String>()
            ),
            Value::Output(dependency, output) => format!("\"${{{}.{output}}}\"", dependency.name()),
            Value::Tagged(text, dependency) => {
                format!("(builtins.substring 0 0 \"${{{}}}\" + \"{text}\")", dependency.name())
            }
            Value::Whole(dependency) => dependency.name().into(),
            Value::DeepPath(dependency) => format!("{}.drvPath", dependency.name()),
            Value::PlainDerivationPath(dependency) => {
                format!("(builtins.unsafeDiscardOutputDependency {}.drvPath)", dependency.name())
            }
            Value::Discarded(dependency) => {
                format!("(builtins.unsafeDiscardStringContext \"${{{}}}\")", dependency.name())
            }
            Value::WrittenFile => "(builtins.toFile \"written\" \"hello\")".into(),
            Value::CopiedFile => SOURCE_FILE.into(),
            Value::ToString(inner) => format!("{{ __toString = _: {}; }}", inner.render()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    MissingBuilder,
    MissingSystem,
    WrongType,
    ContextNotAllowed,
    BadHashMode,
    BadHashAlgorithm,
    BadHash,
    UnsupportedHashForMethod,
    LoneHashAttribute,
    MissingFeature,
    BadOutputName,
    DuplicateOutput,
    NoOutputs,
    FixedNeedsOnlyOut,
    ContentAddressedAndImpure,
    BadDerivationSuffix,
    BadPlatform,
    BadEncoding,
    ReservedKey,
    RawException,
    ProcessAborts,
}

//VC: differences between nix and the manual that this harness already found; each can be switched off to see its counterexample
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Deviation {
    UnknownAlgorithmIgnored,
    LoneHashAttributesIgnored,
    FloatingDefaults,
    StructuredNullRejected,
    FloatingOutputNamesUnchecked,
    EmptyOutputNameAccepted,
    ImpureIgnoredForFixed,
    TextHashAborts,
    FloatingHashUnchecked,
    PlatformUnchecked,
    StructuredBuilderOnlyString,
    BrokenEncodingRawException,
    NonFiniteBecomesNull,
}
pub const DEVIATIONS: [Deviation; 13] = [
    Deviation::UnknownAlgorithmIgnored,
    Deviation::LoneHashAttributesIgnored,
    Deviation::FloatingDefaults,
    Deviation::StructuredNullRejected,
    Deviation::FloatingOutputNamesUnchecked,
    Deviation::EmptyOutputNameAccepted,
    Deviation::ImpureIgnoredForFixed,
    Deviation::TextHashAborts,
    Deviation::FloatingHashUnchecked,
    Deviation::PlatformUnchecked,
    Deviation::StructuredBuilderOnlyString,
    Deviation::BrokenEncodingRawException,
    Deviation::NonFiniteBecomesNull,
];

#[derive(Clone, Debug, PartialEq)]
pub enum Address {
    Path(String),
    Deferred,
    Fixed { method: &'static str, algorithm: &'static str, hash: String, path: String },
    Floating { method: &'static str, algorithm: &'static str },
    Impure { method: &'static str, algorithm: &'static str },
}

#[derive(Clone, Debug, Default)]
pub struct Derivation {
    pub name: String,
    pub outputs: BTreeMap<String, Address>,
    pub sources: BTreeSet<String>,
    pub derivations: BTreeMap<String, BTreeSet<String>>,
    pub platform: String,
    pub builder: String,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub structured: Option<String>,
}

//VC: how a derivation enters the hash of the derivations that use it
#[derive(Clone, Debug)]
pub enum Masked {
    Whole(String),
    PerOutput(BTreeMap<String, String>),
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Instantiated {
    pub derivation: Derivation,
    pub path: String,
    //VC: the text each output attribute evaluates to
    pub output_texts: BTreeMap<String, String>,
    pub masked: Masked,
}

//VC: ATerm string with the five documented escapes
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted + "\""
}

//VC: stands for the single byte 0xC3, which a Rust string cannot hold
const BROKEN: &str = "\u{FFFD}";

//VC: the bytes that nix hashes
fn raw(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, piece) in text.split(BROKEN).enumerate() {
        if index > 0 {
            bytes.push(0xC3);
        }
        bytes.extend(piece.as_bytes());
    }
    bytes
}

fn verbatim(text: &str) -> String {
    format!("\"{text}\"")
}

fn list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(","))
}

fn path_name(name: &str, output: &str) -> String {
    if output == "out" { name.to_string() } else { format!("{name}-{output}") }
}

fn method_prefix(method: &str) -> &'static str {
    match method {
        "nar" => "r:",
        "text" => "text:",
        "git" => "git:",
        _ => "",
    }
}

impl Derivation {
    //VC: the ATerm; `inputs` replaces the input derivation paths when masking
    pub fn encode(&self, inputs: &BTreeMap<String, BTreeSet<String>>) -> String {
        let outputs = list(self.outputs.iter().map(|(name, address)| {
            let (path, algorithm, hash) = match address {
                Address::Path(path) => (path.clone(), String::new(), String::new()),
                Address::Deferred => Default::default(),
                Address::Fixed { method, algorithm, hash, path } => {
                    (path.clone(), format!("{}{algorithm}", method_prefix(method)), hash.clone())
                }
                Address::Floating { method, algorithm } => {
                    (String::new(), format!("{}{algorithm}", method_prefix(method)), String::new())
                }
                Address::Impure { method, algorithm } => {
                    (String::new(), format!("{}{algorithm}", method_prefix(method)), "impure".into())
                }
            };
            format!("({},{},{},{})", verbatim(name), verbatim(&path), verbatim(&algorithm), verbatim(&hash))
        }));
        let input_derivations = list(
            inputs.iter().map(|(key, names)| format!("({},{})", verbatim(key), list(names.iter().map(|n| verbatim(n))))),
        );
        let mut environment = self.environment.clone();
        if let Some(structured) = &self.structured {
            environment.insert("__json".into(), structured.clone());
        }
        format!(
            "Derive({outputs},{input_derivations},{},{},{},{},{})",
            list(self.sources.iter().map(|path| verbatim(path))),
            verbatim(&self.platform),
            quote(&self.builder),
            list(self.arguments.iter().map(|argument| quote(argument))),
            list(environment.iter().map(|(name, value)| format!("({},{})", quote(name), quote(value)))),
        )
    }

    pub fn store_path(&self) -> String {
        let references: BTreeSet<String> = self.sources.iter().chain(self.derivations.keys()).cloned().collect();
        store_path(
            &type_with_references("text", references.iter()),
            &sha256(&raw(&self.encode(&self.derivations))),
            &format!("{}.drv", self.name),
        )
    }

    //VC: input masking; None when an input's outputs are not known before building
    fn masked_inputs(&self, world: &World) -> Option<BTreeMap<String, BTreeSet<String>>> {
        let mut masked: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (path, outputs) in &self.derivations {
            match &world.by_path(path).masked {
                Masked::Unknown => return None,
                Masked::Whole(hash) => masked.entry(hash.clone()).or_default().extend(outputs.iter().cloned()),
                Masked::PerOutput(hashes) => {
                    for output in outputs {
                        masked.entry(hashes[output].clone()).or_default().insert("out".into());
                    }
                }
            }
        }
        Some(masked)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Context {
    Source(String),
    Output(String, String),
    Deep(Dependency),
}

//VC: the dependencies, instantiated by the oracle itself
#[derive(Default)]
pub struct World {
    pub dependencies: BTreeMap<Dependency, Instantiated>,
}

impl World {
    fn by_path(&self, path: &str) -> &Instantiated {
        self.dependencies.values().find(|dependency| dependency.path == path).expect("unknown input derivation")
    }

    //VC: attributes of the fixed dependencies
    pub fn dependency_attributes(dependency: Dependency) -> Vec<(&'static str, Value)> {
        let mut attributes =
            vec![("name", Value::Text(dependency.name())), ("system", Value::Text("s")), ("builder", Value::Text("/b"))];
        match dependency {
            Dependency::InputAddressed => {
                attributes.push(("outputs", Value::List(vec![Value::Text("out"), Value::Text("dev")])));
                attributes.push(("source", Value::WrittenFile));
            }
            Dependency::Fixed => {
                attributes.push(("outputHash", Value::Text(SRI_SHA256)));
                attributes.push(("outputHashAlgo", Value::Text("sha256")));
                attributes.push(("outputHashMode", Value::Text("flat")));
            }
            Dependency::Floating => {
                attributes.push(("__contentAddressed", Value::Boolean(true)));
                attributes.push(("outputHashAlgo", Value::Text("sha256")));
                attributes.push(("outputHashMode", Value::Text("nar")));
            }
            Dependency::Top => attributes.push(("needs", Value::Output(Dependency::InputAddressed, "dev"))),
        }
        attributes
    }
}

//VC: the one set of dependencies
pub fn world() -> &'static World {
    static WORLD: OnceLock<World> = OnceLock::new();
    WORLD.get_or_init(|| {
        let mut world = World::default();
        for dependency in DEPENDENCIES {
            let attributes = World::dependency_attributes(dependency).into_iter().collect();
            let instantiated = Oracle { world: &world, tolerated: &BTreeSet::new() }
                .instantiate(&attributes, ALL_FEATURES)
                .expect("dependencies are legal");
            world.dependencies.insert(dependency, instantiated);
        }
        world
    })
}

pub struct Oracle<'a> {
    pub world: &'a World,
    pub tolerated: &'a BTreeSet<Deviation>,
}

type Problems = BTreeSet<Problem>;

impl Oracle<'_> {
    fn tolerates(&self, deviation: Deviation) -> bool {
        self.tolerated.contains(&deviation)
    }

    //VC: derivations.md, "Attribute values are translated to environment variables as follows"
    fn to_text(&self, value: &Value, context: &mut BTreeSet<Context>) -> Result<String, Problem> {
        let written = store_path("text", &sha256(b"hello"), "written");
        let copied = store_path("source", &sha256(&archive_of_file(b"copied\n")), "file.txt");
        Ok(match value {
            Value::Null | Value::Boolean(false) => String::new(),
            Value::Boolean(true) => "1".into(),
            Value::Integer(number) => number.to_string(),
            Value::Float(_, text, _) => text.to_string(),
            Value::Text(text) => text.to_string(),
            Value::BrokenText => BROKEN.into(),
            Value::List(items) => {
                items.iter().map(|item| self.to_text(item, context)).collect::<Result<Vec<_>, _>>()?.join(" ")
            }
            Value::Attributes(members) => match members.iter().find(|(name, _)| *name == "outPath") {
                Some((_, inner)) => self.to_text(inner, context)?,
                None => return Err(Problem::WrongType),
            },
            Value::ToString(inner) => self.to_text(inner, context)?,
            Value::Output(dependency, output) => {
                let dependency = &self.world.dependencies[dependency];
                context.insert(Context::Output(dependency.path.clone(), output.to_string()));
                dependency.output_texts[*output].clone()
            }
            Value::Tagged(text, dependency) => {
                context.insert(Context::Output(self.world.dependencies[dependency].path.clone(), "out".into()));
                text.to_string()
            }
            Value::Whole(dependency) => self.to_text(&Value::Output(*dependency, "out"), context)?,
            Value::DeepPath(dependency) => {
                context.insert(Context::Deep(*dependency));
                self.world.dependencies[dependency].path.clone()
            }
            Value::PlainDerivationPath(dependency) => {
                let path = self.world.dependencies[dependency].path.clone();
                context.insert(Context::Source(path.clone()));
                path
            }
            Value::Discarded(dependency) => self.world.dependencies[dependency].output_texts["out"].clone(),
            Value::WrittenFile => {
                context.insert(Context::Source(written.clone()));
                written
            }
            Value::CopiedFile => {
                context.insert(Context::Source(copied.clone()));
                copied
            }
        })
    }

    //VC: builtins.toJSON documentation: same values, derivations and paths become their store path
    fn to_json(&self, value: &Value, context: &mut BTreeSet<Context>) -> Result<String, Problem> {
        Ok(match value {
            Value::Null => "null".into(),
            Value::Boolean(value) => value.to_string(),
            Value::Integer(value) => value.to_string(),
            Value::Float(_, _, Some(text)) => text.to_string(),
            Value::Float(_, _, None) if self.tolerates(Deviation::NonFiniteBecomesNull) => "null".into(),
            Value::Float(..) => return Err(Problem::BadEncoding),
            Value::List(items) => list(
                items.iter().map(|item| self.to_json(item, context)).collect::<Result<Vec<_>, _>>()?.into_iter(),
            ),
            Value::Attributes(members) => {
                if let Some((_, inner)) = members.iter().find(|(name, _)| *name == "outPath") {
                    return self.to_json(inner, context);
                }
                let mut sorted = BTreeMap::new();
                for (name, value) in members {
                    sorted.insert(name, self.to_json(value, context)?);
                }
                let members: Vec<_> = sorted.iter().map(|(name, value)| format!("\"{name}\":{value}")).collect();
                format!("{{{}}}", members.join(","))
            }
            Value::BrokenText if self.tolerates(Deviation::BrokenEncodingRawException) => {
                return Err(Problem::RawException);
            }
            Value::BrokenText => return Err(Problem::BadEncoding),
            other => quote(&self.to_text(other, context)?),
        })
    }

    //VC: an attribute that must be a string (or, for the builder, a path)
    fn to_plain_string(
        &self, structured: bool, value: &Value, context: &mut BTreeSet<Context>, may_have_context: bool,
    ) -> Result<String, Problem> {
        if !structured {
            return self.to_text(value, context);
        }
        let is_string = matches!(
            value,
            Value::Text(_)
                | Value::Output(..)
                | Value::Tagged(..)
                | Value::DeepPath(_)
                | Value::PlainDerivationPath(_)
                | Value::Discarded(_)
                | Value::WrittenFile
        );
        let mut own = BTreeSet::new();
        let text = self.to_text(value, &mut own)?;
        if !is_string {
            return Err(Problem::WrongType);
        }
        if !own.is_empty() && !may_have_context {
            return Err(Problem::ContextNotAllowed);
        }
        context.extend(own);
        Ok(text)
    }

    //VC: store-path.md, "Name"
    fn valid_name(name: &str) -> bool {
        let first = name.split('-').next().unwrap_or("");
        !name.is_empty()
            && first != "."
            && first != ".."
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-._?=".contains(c))
    }

    //VC: algorithm and hash as lower-case base 16
    fn parse_hash(text: &str, algorithm: Option<&'static str>) -> Result<(&'static str, String), Problem> {
        let known: [(&str, &'static str, &str); 5] = [
            (SRI_SHA256, "sha256", SHA256_OF_NOTHING),
            (SRI_SHA512, "sha512", SHA512_OF_NOTHING),
            (SHA256_OF_NOTHING, "sha256", SHA256_OF_NOTHING),
            (SHA512_OF_NOTHING, "sha512", SHA512_OF_NOTHING),
            (SHA1_OF_NOTHING, "sha1", SHA1_OF_NOTHING),
        ];
        if text.is_empty() {
            let algorithm = algorithm.ok_or(Problem::BadHash)?;
            let length = match algorithm {
                "sha512" => 128,
                "sha256" => 64,
                _ => 40,
            };
            return Ok((algorithm, "0".repeat(length)));
        }
        let (_, own, hash) = known.iter().find(|(source, ..)| *source == text).ok_or(Problem::BadHash)?;
        let names_its_algorithm = text.contains('-');
        match algorithm {
            Some(algorithm) if algorithm == *own => Ok((own, hash.to_string())),
            None if names_its_algorithm => Ok((own, hash.to_string())),
            _ => Err(Problem::BadHash),
        }
    }

    //VC: store-path.md for content-addressed objects
    fn fixed_path(method: &str, algorithm: &str, hash: &str, name: &str) -> String {
        let bytes: Vec<u8> = (0..hash.len()).step_by(2).map(|i| u8::from_str_radix(&hash[i..i + 2], 16).unwrap()).collect();
        match (method, algorithm) {
            ("text", "sha256") => store_path("text", &bytes.try_into().unwrap(), name),
            ("nar", "sha256") => store_path("source", &bytes.try_into().unwrap(), name),
            _ => {
                let inner = format!("fixed:out:{}{algorithm}:{hash}:", method_prefix(method));
                store_path("output:out", &sha256(inner.as_bytes()), name)
            }
        }
    }

    //VC: every rule is checked even after the first problem, because the manual gives no order for errors
    pub fn instantiate(&self, attributes: &BTreeMap<&'static str, Value>, features: u8) -> Result<Instantiated, Problems> {
        let mut problems = Problems::new();
        let mut context = BTreeSet::new();
        let mut derivation = Derivation::default();

        let flag = |name: &str, problems: &mut Problems| match attributes.get(name) {
            None | Some(Value::Boolean(false)) => false,
            Some(Value::Boolean(true)) => true,
            Some(_) => {
                problems.insert(Problem::WrongType);
                false
            }
        };
        let structured = flag("__structuredAttrs", &mut problems);
        let ignore_nulls = flag("__ignoreNulls", &mut problems);
        let attributes: BTreeMap<&str, &Value> = attributes
            .iter()
            .filter(|(name, value)| !(ignore_nulls && **value == Value::Null && **name != "__structuredAttrs"))
            .map(|(name, value)| (*name, value))
            .collect();
        let flag = |name: &str, problems: &mut Problems| match attributes.get(name) {
            None | Some(Value::Boolean(false)) => false,
            Some(Value::Boolean(true)) => true,
            Some(_) => {
                problems.insert(Problem::WrongType);
                false
            }
        };
        let content_addressed = flag("__contentAddressed", &mut problems);
        let impure = flag("__impure", &mut problems);
        if (content_addressed && features & CONTENT_ADDRESSED == 0) || (impure && features & IMPURE == 0) {
            problems.insert(Problem::MissingFeature);
        }

        if let Some(Value::Text(name)) = attributes.get("name") {
            derivation.name = name.to_string();
        }

        //VC: every ordinary attribute goes to the environment, or to the JSON
        const NOT_PASSED_ON: [&str; 4] = ["args", "__ignoreNulls", "__contentAddressed", "__impure"];
        let mut members = BTreeMap::new();
        for (name, value) in &attributes {
            if NOT_PASSED_ON.contains(name) || (structured && *name == "__structuredAttrs") {
                continue;
            }
            let converted = if structured {
                self.to_json(value, &mut context).map(|json| drop(members.insert(*name, json)))
            } else if *name == "__json" {
                self.to_text(value, &mut context).map(|json| derivation.structured = Some(json))
            } else {
                self.to_text(value, &mut context)
                    .map(|text| drop(derivation.environment.insert(name.to_string(), text)))
            };
            if let Err(problem) = converted {
                problems.insert(problem);
            }
        }
        if structured {
            let members: Vec<_> = members.iter().map(|(name, value)| format!("\"{name}\":{value}")).collect();
            derivation.structured = Some(format!("{{{}}}", members.join(",")));
        }

        match attributes.get("args") {
            None => {}
            Some(Value::List(items)) => {
                for item in items {
                    match self.to_text(item, &mut context) {
                        Ok(text) => derivation.arguments.push(text),
                        Err(problem) => drop(problems.insert(problem)),
                    }
                }
            }
            Some(_) => drop(problems.insert(Problem::WrongType)),
        }

        let mut string = |name: &str, may_have_context: bool, problems: &mut Problems| -> Option<String> {
            let value = attributes.get(name)?;
            self.to_plain_string(structured, value, &mut context, may_have_context)
                .map_err(|problem| problems.insert(problem))
                .ok()
        };
        //VC: derivations.md: builder is a path or a string
        let builder_is_path = matches!(attributes.get("builder"), Some(Value::CopiedFile));
        match string("builder", true, &mut problems) {
            Some(text) if text.is_empty() => drop(problems.insert(Problem::MissingBuilder)),
            Some(text) => derivation.builder = text,
            None if builder_is_path && !self.tolerates(Deviation::StructuredBuilderOnlyString) => {
                problems.remove(&Problem::WrongType);
                derivation.builder = self.to_text(&Value::CopiedFile, &mut BTreeSet::new()).unwrap();
            }
            None if attributes.contains_key("builder") => {}
            None => drop(problems.insert(Problem::MissingBuilder)),
        }
        let mut string = |name: &str, may_have_context: bool, problems: &mut Problems| -> Option<String> {
            let value = attributes.get(name)?;
            self.to_plain_string(structured, value, &mut context, may_have_context)
                .map_err(|problem| problems.insert(problem))
                .ok()
        };
        match string("system", false, &mut problems) {
            Some(text) if text.is_empty() => drop(problems.insert(Problem::MissingSystem)),
            Some(text) => derivation.platform = text,
            None if attributes.contains_key("system") => {}
            None => drop(problems.insert(Problem::MissingSystem)),
        }
        //VC: derivation-aterm.md: the platform cannot contain any character that needs an escape
        if derivation.platform.contains(['"', '\\', '\n', '\r', '\t']) && !self.tolerates(Deviation::PlatformUnchecked) {
            problems.insert(Problem::BadPlatform);
        }

        let null_algorithm = attributes.get("outputHashAlgo") == Some(&&Value::Null);
        let algorithm: Option<&'static str> =
            if null_algorithm && !(structured && self.tolerates(Deviation::StructuredNullRejected)) {
                None
            } else {
                match string("outputHashAlgo", false, &mut problems).as_deref() {
                    None => None,
                    Some("sha256") => Some("sha256"),
                    Some("sha512") => Some("sha512"),
                    Some("sha1") => Some("sha1"),
                    Some(_) if self.tolerates(Deviation::UnknownAlgorithmIgnored) => None,
                    Some(_) => {
                        problems.insert(Problem::BadHashAlgorithm);
                        None
                    }
                }
            };
        let method: Option<&'static str> = match string("outputHashMode", false, &mut problems).as_deref() {
            None => None,
            Some("flat") => Some("flat"),
            Some("recursive") | Some("nar") => Some("nar"),
            Some("text") => Some("text"),
            Some("git") => Some("git"),
            Some(_) => {
                problems.insert(Problem::BadHashMode);
                None
            }
        };
        if (method == Some("text") && features & DYNAMIC == 0) || (method == Some("git") && features & GIT_HASHING == 0) {
            problems.insert(Problem::MissingFeature);
        }
        let output_hash = string("outputHash", false, &mut problems);

        let mut outputs = vec!["out".to_string()];
        if let Some(value) = attributes.get("outputs") {
            outputs.clear();
            match value {
                Value::List(items) => {
                    for item in items {
                        match self.to_plain_string(structured, item, &mut context, false) {
                            Ok(text) if structured => outputs.push(text),
                            Ok(text) => outputs.extend(text.split_whitespace().map(str::to_string)),
                            Err(problem) => drop(problems.insert(problem)),
                        }
                    }
                    if outputs.is_empty() {
                        problems.insert(Problem::NoOutputs);
                    }
                }
                _ => drop(problems.insert(if structured { Problem::WrongType } else { Problem::NoOutputs })),
            }
        }
        if outputs.iter().collect::<BTreeSet<_>>().len() != outputs.len() {
            problems.insert(Problem::DuplicateOutput);
        }
        let kind_is_floating = output_hash.is_none() && (content_addressed || impure);
        for output in &outputs {
            let unchecked = (kind_is_floating && self.tolerates(Deviation::FloatingOutputNamesUnchecked))
                || (output.is_empty() && self.tolerates(Deviation::EmptyOutputNameAccepted));
            if output == "drvPath" || (!Self::valid_name(output) && !unchecked) {
                problems.insert(Problem::BadOutputName);
            }
            if output == "__json" {
                problems.insert(Problem::ReservedKey);
            }
        }

        if derivation.name.ends_with(".drv") {
            let makes_a_derivation = method == Some("text")
                && (output_hash.is_some()
                    || content_addressed
                    || impure
                    || self.tolerates(Deviation::LoneHashAttributesIgnored));
            if !(makes_a_derivation && outputs == ["out"]) {
                problems.insert(Problem::BadDerivationSuffix);
            }
        }

        let supported = |method: &str, algorithm: &str| match method {
            "text" => algorithm == "sha256",
            "git" => algorithm == "sha1" || algorithm == "sha256",
            _ => true,
        };
        let mut addresses = BTreeMap::new();
        if let Some(text) = &output_hash {
            if outputs != ["out"] {
                problems.insert(Problem::FixedNeedsOnlyOut);
            }
            if impure && !self.tolerates(Deviation::ImpureIgnoredForFixed) {
                problems.insert(Problem::ContentAddressedAndImpure);
            }
            match Self::parse_hash(text, algorithm) {
                Err(problem) => drop(problems.insert(problem)),
                Ok((algorithm, hash)) => {
                    let method = method.unwrap_or("flat");
                    if !supported(method, algorithm) {
                        let aborts = method == "text" && self.tolerates(Deviation::TextHashAborts);
                        problems.insert(if aborts { Problem::ProcessAborts } else { Problem::UnsupportedHashForMethod });
                    } else {
                        let path = Self::fixed_path(method, algorithm, &hash, &derivation.name);
                        derivation.environment.insert("out".into(), path.clone());
                        addresses.insert("out".to_string(), Address::Fixed { method, algorithm, hash, path });
                    }
                }
            }
        } else if content_addressed || impure {
            if content_addressed && impure {
                problems.insert(Problem::ContentAddressedAndImpure);
            }
            if (method.is_none() || algorithm.is_none()) && !self.tolerates(Deviation::FloatingDefaults) {
                problems.insert(Problem::LoneHashAttribute);
            }
            let method = method.unwrap_or("nar");
            let algorithm = algorithm.unwrap_or("sha256");
            if !supported(method, algorithm) && !self.tolerates(Deviation::FloatingHashUnchecked) {
                problems.insert(Problem::UnsupportedHashForMethod);
            }
            for output in &outputs {
                let placeholder = format!("/{}", nix32(&sha256(format!("nix-output:{output}").as_bytes())));
                derivation.environment.insert(output.clone(), placeholder);
                let address = if impure {
                    Address::Impure { method, algorithm }
                } else {
                    Address::Floating { method, algorithm }
                };
                addresses.insert(output.clone(), address);
            }
        } else {
            if (attributes.contains_key("outputHashMode")
                || (attributes.contains_key("outputHashAlgo") && !null_algorithm))
                && !self.tolerates(Deviation::LoneHashAttributesIgnored)
            {
                problems.insert(Problem::LoneHashAttribute);
            }
            for output in &outputs {
                derivation.environment.insert(output.clone(), String::new());
                addresses.insert(output.clone(), Address::Deferred);
            }
        }
        derivation.outputs = addresses;

        for element in context {
            match element {
                Context::Source(path) => drop(derivation.sources.insert(path)),
                Context::Output(path, output) => {
                    derivation.derivations.entry(path).or_default().insert(output);
                }
                //VC: string-context.md: the build closure, every derivation in it and all their outputs
                Context::Deep(dependency) => {
                    let mut pending = vec![self.world.dependencies[&dependency].path.clone()];
                    while let Some(path) = pending.pop() {
                        let member = self.world.by_path(&path);
                        derivation.sources.insert(path.clone());
                        derivation.sources.extend(member.derivation.sources.iter().cloned());
                        derivation
                            .derivations
                            .entry(path)
                            .or_default()
                            .extend(member.derivation.outputs.keys().cloned());
                        pending.extend(member.derivation.derivations.keys().cloned());
                    }
                }
            }
        }

        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(self.complete(derivation))
    }

    //VC: input-address.md: fill in the output paths, then compute the path and the hash used by dependents
    fn complete(&self, mut derivation: Derivation) -> Instantiated {
        let masked_inputs = derivation.masked_inputs(self.world);
        let is_input_addressed = derivation.outputs.values().any(|address| *address == Address::Deferred);
        if let (true, Some(inputs)) = (is_input_addressed, &masked_inputs) {
            let hash = sha256(&raw(&derivation.encode(inputs)));
            for (output, address) in derivation.outputs.iter_mut() {
                let path = store_path(&format!("output:{output}"), &hash, &path_name(&derivation.name, output));
                derivation.environment.insert(output.clone(), path.clone());
                *address = Address::Path(path);
            }
        }
        let path = derivation.store_path();
        let masked = match derivation.outputs.values().next().unwrap() {
            Address::Path(_) => {
                Masked::Whole(hex(&sha256(&raw(&derivation.encode(masked_inputs.as_ref().unwrap())))))
            }
            Address::Fixed { method, algorithm, hash, path } => {
                let text = format!("fixed:out:{}{algorithm}:{hash}:{path}", method_prefix(method));
                Masked::PerOutput(BTreeMap::from([("out".into(), hex(&sha256(text.as_bytes())))]))
            }
            _ => Masked::Unknown,
        };
        let output_texts = derivation
            .outputs
            .iter()
            .map(|(output, address)| {
                let text = match address {
                    Address::Path(path) | Address::Fixed { path, .. } => path.clone(),
                    //VC: a placeholder made from the hash part of the derivation path and the output's path name
                    _ => {
                        let hash_part = &path["/nix/store/".len()..][..32];
                        let clear =
                            format!("nix-upstream-output:{hash_part}:{}", path_name(&derivation.name, output));
                        format!("/{}", nix32(&sha256(clear.as_bytes())))
                    }
                };
                (output.clone(), text)
            })
            .collect();
        Instantiated { derivation, path, output_texts, masked }
    }
}
