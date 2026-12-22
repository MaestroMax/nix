use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeMap;

#[cxx::bridge]
mod ffi {
    //VC: each field is the encoded bytes, or "error: " and the message
    struct Encodings {
        reference: Vec<u8>,
        first: Vec<u8>,
        second: Vec<u8>,
        copied: Vec<u8>,
        reparsed: Vec<u8>,
        primop: Vec<u8>,
        tree_kept: bool,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn encode(source: &[u8]) -> Result<Encodings>;
    }
}

const ENTRY_LIMIT: usize = 3;
//VC: raw bytes inside a nix string literal, including order traps (upper case, empty, quote) and invalid UTF-8
const KEYS: [&[u8]; 7] = [b"a", b"b", b"B", b"", b"a\\\"", "é".as_bytes(), b"\xff"];
const VALUES: [&[u8]; 23] = [
    b"null", b"true", b"false", b"0", b"(-1)", b"9223372036854775807", b"1.0", b"0.1", b"1.0e300", b"(1.0e308 * 10)",
    b"\"\"", b"\"\\n\\t\\\\\\\"\"", "\"é\u{1F600}\"".as_bytes(), b"\"\x01\x7f\"", b"\"\xff\"", b"\"ok\xc3\"",
    b"[ ]", b"[ 1 \"a\" [ ] ]", b"{ }", b"{ b = 1; a = { c = null; }; }", b"{ \"\\\"\" = [ \"\xc3(\" ]; }",
    b"{ outPath = \"x\"; b = 1; }", b"{ __toString = self: \"y\"; }",
];

//VC: an attribute set under construction: key number to value number
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Attributes {
    entries: BTreeMap<usize, usize>,
}

impl Attributes {
    //VC: the nix source of this attribute set
    fn source(&self) -> Vec<u8> {
        let mut source = b"{ ".to_vec();
        for (key, value) in &self.entries {
            source.extend([b"\"", KEYS[*key], b"\" = ", VALUES[*value], b"; "].concat());
        }
        source.push(b'}');
        source
    }
}

impl Machine for Attributes {
    type Event = (usize, usize);
    type Output = ();

    fn step(&mut self, (key, value): (usize, usize), _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.entries.len() == ENTRY_LIMIT || self.entries.contains_key(&key) {
            return Err(Disabled);
        }
        self.entries.insert(key, value);
        Ok(())
    }

    //VC: rule: every way to encode the attributes gives the bytes (or the error) of the original json(tree).dump()
    fn invariant(&self) -> Result<(), &'static str> {
        let result = ffi::encode(&self.source()).expect("evaluation must not fail for these inputs");
        if result.first != result.reference {
            return Err("FirstEncodingMatchesReference");
        }
        if result.second != result.reference {
            return Err("RepeatedEncodingMatchesReference");
        }
        if result.copied != result.reference {
            return Err("EncodingOfCopyMatchesReference");
        }
        if result.reparsed != result.reference {
            return Err("ParseThenEncodeRoundTrips");
        }
        if result.primop != result.reference {
            return Err("ToJsonMatchesReference");
        }
        if !result.tree_kept {
            return Err("TreeIsUnchangedByEncoding");
        }
        Ok(())
    }
}

impl Explore for Attributes {
    fn events(&self, out: &mut Vec<(usize, usize)>) {
        for key in (0..KEYS.len()).filter(|key| !self.entries.contains_key(key)) {
            out.extend((0..VALUES.len()).map(|value| (key, value)));
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    ffi::nix_init();
    let sample = Attributes { entries: BTreeMap::from([(0, 14), (1, 11), (2, 9)]) };
    println!("sample {}", String::from_utf8_lossy(&ffi::encode(&sample.source()).unwrap().reference));
    let result = klaw::checker(Attributes { entries: BTreeMap::new() })
        .cover("invalid UTF-8 in a value after a valid entry", |s, _| s.entries.len() >= 2 && s.entries.values().any(|v| *v == 14))
        .cover("invalid UTF-8 in a key", |s, _| s.entries.contains_key(&6))
        .cover("infinite float", |s, _| s.entries.values().any(|v| *v == 9))
        .check();
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
