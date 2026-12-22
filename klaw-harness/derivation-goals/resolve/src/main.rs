use klaw::{Disabled, Explore, Machine};

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Debug)]
    struct Description {
        kind: u8,
        inputs: u8,
        builder: String,
        argument: String,
        environment_value: String,
        environment_name: String,
        json: String,
    }
    #[derive(Clone, Debug)]
    struct Mapping {
        input: u8,
        path: String,
    }
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct Rendered {
        present: bool,
        has_deferred_output: bool,
        text: String,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn placeholder(input: u8) -> String;
        fn resolve(description: &Description, mapping: &[Mapping]) -> Result<Rendered>;
        fn resolve_twice(description: &Description, mapping: &[Mapping]) -> Result<Rendered>;
        fn instantiate(description: &Description, sources: &[String]) -> Result<Rendered>;
    }
}

const BUILT_INPUTS: u8 = 5;
const FIELD_COUNT: usize = 5;
const SOURCE: &str = "/nix/store/g1w7hy3qg1w7hy3qg1w7hy3qg1w7hy3q-source";

//VC: what one text field holds
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Text {
    Plain,
    //VC: placeholder of a possible input, whether or not the derivation really has that input
    Reference(u8),
    OwnOutput,
    //VC: two placeholders with nothing between them, then the first again
    Adjacent,
    //VC: a placeholder with its last character missing
    Truncated,
}

//VC: fields are builder, argument, environment value, environment name, structured attributes
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Case {
    kind: u8,
    inputs: u8,
    missing: u8,
    same_path: bool,
    fields: [Text; FIELD_COUNT],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Add(u8),
    Lose(u8),
    SamePath,
    Write(usize, Text),
}

thread_local! {
    static PLACEHOLDERS: Vec<String> = (0..=5).map(ffi::placeholder).collect();
}

impl Case {
    fn realised(&self, input: u8) -> String {
        //VC: with same_path the inputs 0 and 2 were realised as one path (early cut-off)
        let index = if self.same_path && input == 2 { 0 } else { input };
        format!("/nix/store/{}g1w7hy3qg1w7hy3qg1w7hy3qg1w7hy3-real", (b'0' + index) as char)
    }
    //VC: before resolution every reference is a placeholder; after it, references to real inputs are realised paths
    fn text(&self, field: usize, resolved: bool) -> String {
        let reference = |input: u8| {
            if resolved && self.inputs & (1 << input) != 0 {
                self.realised(input)
            } else {
                PLACEHOLDERS.with(|all| all[input as usize].clone())
            }
        };
        match self.fields[field] {
            Text::Plain => "plain".into(),
            Text::Reference(input) => format!("a{}/b", reference(input)),
            Text::OwnOutput => format!("a{}/b", PLACEHOLDERS.with(|all| all[5].clone())),
            Text::Adjacent => format!("{}{}{}", reference(0), reference(3), reference(0)),
            Text::Truncated => PLACEHOLDERS.with(|all| all[0][..all[0].len() - 1].to_string()),
        }
    }
    fn describe(&self, resolved: bool) -> ffi::Description {
        let json = if self.fields[4] == Text::Plain {
            String::new()
        } else {
            let text = self.text(4, resolved);
            format!(r#"{{"key":"{text}","list":["{text}",1,null],"{text}":{{"inner":true}}}}"#)
        };
        ffi::Description {
            kind: self.kind,
            inputs: if resolved { 0 } else { self.inputs },
            builder: self.text(0, resolved),
            argument: self.text(1, resolved),
            environment_value: self.text(2, resolved),
            environment_name: self.text(3, resolved),
            json,
        }
    }
}

impl Machine for Case {
    type Event = Change;
    type Output = ();

    fn step(&mut self, change: Change, _: &mut Vec<()>) -> Result<(), Disabled> {
        match change {
            Change::Add(input) if self.inputs & (1 << input) == 0 && self.inputs.count_ones() < 3 => self.inputs |= 1 << input,
            Change::Lose(input) if self.inputs & (1 << input) != 0 && self.missing == 0 => self.missing = 1 << input,
            Change::SamePath if !self.same_path && self.inputs & 0b101 == 0b101 => self.same_path = true,
            Change::Write(field, text)
                if self.fields[field] == Text::Plain && self.fields.iter().filter(|text| **text != Text::Plain).count() < 2 =>
            {
                self.fields[field] = text
            }
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let present: Vec<u8> = (0..BUILT_INPUTS).filter(|input| self.inputs & (1 << input) != 0).collect();
        let mapping: Vec<ffi::Mapping> = present
            .iter()
            .filter(|input| self.missing & (1 << **input) == 0)
            .map(|input| ffi::Mapping { input: *input, path: self.realised(*input) })
            .collect();
        let before = self.describe(false);
        let resolved = ffi::resolve(&before, &mapping).map_err(|_| "ResolvingDoesNotThrow")?;
        if self.missing != 0 {
            return if resolved.present { Err("UnknownInputStopsResolution") } else { Ok(()) };
        }
        if !resolved.present {
            return Err("KnownInputsResolve");
        }
        let mut sources: Vec<String> = present.iter().map(|input| self.realised(*input)).collect();
        sources.push(SOURCE.into());
        let expected = ffi::instantiate(&self.describe(true), &sources).map_err(|_| "OracleDoesNotThrow")?;
        if resolved != expected {
            println!("resolved {}\nexpected {}", resolved.text, expected.text);
            return Err("OnlyInputsAreReplaced");
        }
        if resolved.has_deferred_output {
            return Err("ResolvedOutputsAreKnown");
        }
        let again = ffi::resolve_twice(&before, &mapping).map_err(|_| "ResolvingTwiceDoesNotThrow")?;
        if again != resolved { Err("Idempotent") } else { Ok(()) }
    }
}

impl Explore for Case {
    fn events(&self, out: &mut Vec<Change>) {
        out.extend((0..BUILT_INPUTS).map(Change::Add));
        out.extend((0..BUILT_INPUTS).map(Change::Lose));
        out.push(Change::SamePath);
        for field in 0..FIELD_COUNT {
            out.extend((0..BUILT_INPUTS).map(|input| Change::Write(field, Text::Reference(input))));
            out.extend([Text::OwnOutput, Text::Adjacent, Text::Truncated].map(|text| Change::Write(field, text)));
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    let kind: u8 = std::env::args().nth(1).map_or(0, |text| text.parse().unwrap());
    ffi::nix_init();
    let start = Case { kind, inputs: 0, missing: 0, same_path: false, fields: [Text::Plain; FIELD_COUNT] };
    let result = klaw::checker(start)
        .cover("two inputs realised as one path", |case: &Case, _| case.same_path)
        .cover("reference to something that is not an input", |case: &Case, _| {
            case.fields.iter().any(|text| matches!(text, Text::Reference(input) if case.inputs & (1 << input) == 0))
        })
        .cover("nested dynamic input in structured attributes", |case: &Case, _| case.fields[4] == Text::Reference(4) && case.inputs & 16 != 0)
        .cover("an input is unknown", |case: &Case, _| case.missing != 0)
        .check();
    match result {
        Ok(covered) => println!("PASS kind {kind} {:?}", covered.stats),
        Err(error) => {
            println!("FAIL kind {kind} {error}");
            std::process::exit(1);
        }
    }
}
