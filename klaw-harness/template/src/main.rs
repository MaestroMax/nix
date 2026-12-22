use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeMap;

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct AttrPlain {
        name: u32,
        value: u32,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn bindings_iterate(attrs: &[AttrPlain], layer_lengths: &[u32]) -> Vec<AttrPlain>;
        fn bindings_get(attrs: &[AttrPlain], layer_lengths: &[u32], names: &[u32]) -> Vec<u32>;
        fn bindings_size(attrs: &[AttrPlain], layer_lengths: &[u32]) -> u32;
    }
}

const NAME_COUNT: u32 = 3;
const LAYER_LIMIT: usize = 4;

//VC: A stack of attribute-set layers. Each layer is a bitmask of the names it defines.
//VC: State is plain Rust data; the C++ Bindings are rebuilt inside every check.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LayeredBindings {
    layers: Vec<u8>,
}

impl LayeredBindings {
    //VC: value id encodes (layer, name) so that a wrong override is visible
    fn value_id(layer: usize, name: u32) -> u32 {
        layer as u32 * 10 + name + 1
    }

    //VC: flatten into the shape the shim wants
    fn flatten(&self) -> (Vec<ffi::AttrPlain>, Vec<u32>) {
        let mut attrs = Vec::new();
        let mut lengths = Vec::new();
        for (layer, mask) in self.layers.iter().enumerate() {
            let before = attrs.len();
            //VC: descending insertion order, so Bindings::sort has work to do
            for name in (0..NAME_COUNT).rev().filter(|name| mask & (1 << name) != 0) {
                attrs.push(ffi::AttrPlain { name, value: Self::value_id(layer, name) });
            }
            lengths.push((attrs.len() - before) as u32);
        }
        (attrs, lengths)
    }

    //VC: the oracle: `a // b` semantics, later layers win, names in ascending order
    fn oracle(&self) -> BTreeMap<u32, u32> {
        let mut merged = BTreeMap::new();
        for (layer, mask) in self.layers.iter().enumerate() {
            for name in (0..NAME_COUNT).filter(|name| mask & (1 << name) != 0) {
                merged.insert(name, Self::value_id(layer, name));
            }
        }
        merged
    }
}

impl Machine for LayeredBindings {
    type Event = u8;
    type Output = ();

    fn step(&mut self, mask: u8, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.layers.len() == LAYER_LIMIT {
            return Err(Disabled);
        }
        self.layers.push(mask);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        if self.layers.is_empty() {
            return Ok(());
        }
        let (attrs, lengths) = self.flatten();
        let expected = self.oracle();
        let iterated: Vec<(u32, u32)> =
            ffi::bindings_iterate(&attrs, &lengths).iter().map(|a| (a.name, a.value)).collect();
        if iterated != expected.iter().map(|(k, v)| (*k, *v)).collect::<Vec<_>>() {
            return Err("IterationMatchesOracle");
        }
        let names: Vec<u32> = (0..NAME_COUNT).collect();
        let looked_up = ffi::bindings_get(&attrs, &lengths, &names);
        if names.iter().any(|n| looked_up[*n as usize] != expected.get(n).copied().unwrap_or(0)) {
            return Err("LookupMatchesOracle");
        }
        if ffi::bindings_size(&attrs, &lengths) as usize != expected.len() {
            return Err("SizeMatchesOracle");
        }
        Ok(())
    }
}

impl Explore for LayeredBindings {
    fn events(&self, out: &mut Vec<u8>) {
        out.extend(0..(1 << NAME_COUNT));
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    ffi::nix_init();
    let result = klaw::checker(LayeredBindings { layers: vec![] })
        .cover("override", |s, _| s.layers.len() >= 2 && s.layers[0] & s.layers[1] != 0)
        .cover("empty middle layer", |s, _| s.layers.len() >= 3 && s.layers[1] == 0)
        .check();
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
