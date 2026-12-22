use crate::{ffi, report};
use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::Instant;

//VC: "Maximum length of the Bindings layer chains", attr-set.hh
const LAYER_MAXIMUM: u32 = 8;
//VC: 64-bit default of eval-attrset-update-layer-rhs-threshold, eval-settings.hh
const DEFAULT_THRESHOLD: u32 = 16;

//VC: names are bit positions; the first five are pre-interned by the shim in non-alphabetical order
fn name_text(name: u32) -> String {
    if name < 5 { ["a", "b", "c", "d", "e"][name as usize].to_string() } else { format!("k{name:02}") }
}

type NameMask = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum UpdateStep {
    //VC: next = previous // { mask }
    Append(NameMask),
    //VC: next = { mask } // previous
    Prepend(NameMask),
    //VC: next = previous // previous
    WithItself,
    //VC: next = previous // { first } // { second }, one flattened update queue
    AppendInline(NameMask, NameMask),
    //VC: next = previous // (let grouped = { first } // { second }; in grouped), a right operand that is itself layered
    AppendGrouped(NameMask, NameMask),
}

#[derive(PartialEq, Eq, Hash)]
struct UpdateLimits {
    threshold: u32,
    first: Vec<NameMask>,
    steps: Vec<UpdateStep>,
    depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct UpdateChain {
    limits: &'static UpdateLimits,
    first: Option<NameMask>,
    steps: Vec<UpdateStep>,
}

//VC: keeps counterexample traces readable
impl std::fmt::Debug for UpdateLimits {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "threshold {}", self.threshold)
    }
}

//VC: what the documentation promises about one attribute set value
#[derive(Clone, Debug, PartialEq, Eq)]
struct ExpectedSet {
    //VC: name -> (value, source line of the winning definition)
    attrs: BTreeMap<u32, (u32, u32)>,
    layer_count: u32,
}

impl ExpectedSet {
    //VC: operators.md "Update" for the contents; the threshold setting and attr-set.hh for the representation
    fn update(&self, right: &ExpectedSet, threshold: u32) -> ExpectedSet {
        if self.attrs.is_empty() {
            return right.clone();
        }
        if right.attrs.is_empty() {
            return self.clone();
        }
        let mut attrs = self.attrs.clone();
        attrs.extend(right.attrs.iter().map(|(name, value)| (*name, *value)));
        let layered = right.attrs.len() as u32 <= threshold && self.layer_count < LAYER_MAXIMUM;
        ExpectedSet { attrs, layer_count: if layered { self.layer_count + 1 } else { 1 } }
    }

    //VC: the same set written as one literal, which the evaluator always stores flat
    fn literal(&self) -> String {
        let mut text = "{ ".to_string();
        for (name, (value, _)) in &self.attrs {
            write!(text, "{} = {value}; ", name_text(*name)).unwrap();
        }
        text + "}"
    }
}

//VC: writes literals one per line and remembers which line and value each one got
struct SourceWriter {
    text: String,
    line: u32,
}

impl SourceWriter {
    fn literal(&mut self, mask: NameMask) -> ExpectedSet {
        self.text.push('\n');
        self.line += 1;
        let line = self.line;
        let attrs =
            (0..64).filter(|name| mask & (1 << name) != 0).map(|name| (name, (line * 100 + name, line))).collect();
        let expected = ExpectedSet { attrs, layer_count: 1 };
        self.text.push_str(&expected.literal());
        expected
    }
}

//VC: `[ a b ]` as the nix printer writes it
fn list_text(items: impl Iterator<Item = String>) -> String {
    let mut text = "[ ".to_string();
    items.for_each(|item| write!(text, "{item} ").unwrap());
    text + "]"
}

impl UpdateChain {
    //VC: the source of the whole chain and the documented value of every intermediate set
    fn source(&self) -> (String, Vec<ExpectedSet>) {
        let threshold = self.limits.threshold;
        let mut writer = SourceWriter { text: "let s0 =".to_string(), line: 1 };
        let mut sets = vec![writer.literal(self.first.unwrap())];
        for (index, step) in self.steps.iter().enumerate() {
            write!(writer.text, "; s{} = ", index + 1).unwrap();
            let previous = sets.last().unwrap().clone();
            sets.push(match *step {
                UpdateStep::Append(mask) => {
                    write!(writer.text, "s{index} //").unwrap();
                    previous.update(&writer.literal(mask), threshold)
                }
                UpdateStep::Prepend(mask) => {
                    let left = writer.literal(mask);
                    write!(writer.text, " // s{index}").unwrap();
                    left.update(&previous, threshold)
                }
                UpdateStep::WithItself => {
                    write!(writer.text, "s{index} // s{index}").unwrap();
                    previous.update(&previous, threshold)
                }
                UpdateStep::AppendInline(first, second) => {
                    write!(writer.text, "s{index} //").unwrap();
                    let first = writer.literal(first);
                    writer.text.push_str(" //");
                    let second = writer.literal(second);
                    previous.update(&first, threshold).update(&second, threshold)
                }
                UpdateStep::AppendGrouped(first, second) => {
                    write!(writer.text, "s{index} // (let grouped =").unwrap();
                    let first = writer.literal(first);
                    writer.text.push_str(" //");
                    let second = writer.literal(second);
                    writer.text.push_str("; in grouped)");
                    previous.update(&first.update(&second, threshold), threshold)
                }
            });
        }
        (writer.text, sets)
    }

    //VC: run the evaluator on the chain and compare contents, positions, representation and language-level behaviour
    fn verify(&self) -> Result<(), &'static str> {
        let (mut source, sets) = self.source();
        let expected = sets.last().unwrap();
        let flat = expected.literal();
        write!(
            source,
            "; s = s{}; flat = {flat}; in [ s [ (builtins.attrNames s) (builtins.attrValues s) (s == flat) (flat == s) \
             (s == flat // {{ a = 0; }}) (builtins.removeAttrs s [ \"b\" \"missing\" ]) (builtins.mapAttrs (n: v: v + 1) s) \
             (builtins.intersectAttrs s flat) (builtins.intersectAttrs flat s) (builtins.intersectAttrs {{ a = 0; c = 0; }} s) \
             (s ? a) (s ? missing) (builtins.toJSON s == builtins.toJSON flat)",
            sets.len() - 1
        )
        .unwrap();
        //VC: layering shares the older sets, so they must still have their own value afterwards
        for (index, set) in sets.iter().enumerate() {
            write!(source, " (s{index} == {})", set.literal()).unwrap();
        }
        source.push_str(" ] ]");
        let Ok(actual) = ffi::evaluate_update(&source, self.limits.threshold) else {
            return Err("UpdateNeverFails");
        };

        let mut by_name: Vec<(String, u32, u32)> =
            actual.attrs.iter().map(|attr| (attr.name.clone(), attr.value, attr.line)).collect();
        by_name.sort();
        let expected_by_name: Vec<(String, u32, u32)> =
            expected.attrs.iter().map(|(name, (value, line))| (name_text(*name), *value, *line)).collect();
        if by_name != expected_by_name {
            return Err("RightOperandWins");
        }
        if !actual.is_sorted {
            return Err("IterationIsSortedBySymbol");
        }
        if actual.size as usize != expected.attrs.len() {
            return Err("SizeCountsUniqueNames");
        }
        if actual.layer_count != expected.layer_count {
            return Err("LayeringFollowsThresholdAndMaximum");
        }
        if actual.is_full != (actual.layer_count == LAYER_MAXIMUM) || actual.is_layered != (actual.layer_count > 1) {
            return Err("LayerPredicatesMatchLayerCount");
        }

        let with = |attrs: Vec<(u32, u32)>| {
            let mut text = "{ ".to_string();
            attrs.iter().for_each(|(name, value)| write!(text, "{} = {value}; ", name_text(*name)).unwrap());
            text + "}"
        };
        let pairs: Vec<(u32, u32)> = expected.attrs.iter().map(|(name, (value, _))| (*name, *value)).collect();
        let checks = [
            list_text(pairs.iter().map(|(name, _)| format!("\"{}\"", name_text(*name)))),
            list_text(pairs.iter().map(|(_, value)| value.to_string())),
            "true".to_string(),
            "true".to_string(),
            "false".to_string(),
            with(pairs.iter().copied().filter(|(name, _)| *name != 1).collect()),
            with(pairs.iter().map(|(name, value)| (*name, value + 1)).collect()),
            with(pairs.clone()),
            with(pairs.clone()),
            with(pairs.iter().copied().filter(|(name, _)| *name == 0 || *name == 2).collect()),
            expected.attrs.contains_key(&0).to_string(),
            "false".to_string(),
            "true".to_string(),
        ];
        let checks = list_text(checks.into_iter().chain(sets.iter().map(|_| "true".to_string())));
        if actual.checks != checks {
            println!("source:\n{source}\nactual:   {}\nexpected: {checks}", actual.checks);
            return Err("LanguageCannotTellLayeredFromFlat");
        }
        Ok(())
    }

    //VC: documented layer count of the final set
    fn layer_count(&self) -> u32 {
        if self.first.is_none() { 0 } else { self.source().1.last().unwrap().layer_count }
    }
}

impl Machine for UpdateChain {
    type Event = Result<NameMask, UpdateStep>;
    type Output = ();

    fn step(&mut self, event: Self::Event, _: &mut Vec<()>) -> Result<(), Disabled> {
        match (event, self.first) {
            (Ok(mask), None) => self.first = Some(mask),
            (Err(step), Some(_)) if self.steps.len() < self.limits.depth => self.steps.push(step),
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        if self.first.is_none() { Ok(()) } else { self.verify() }
    }
}

impl Explore for UpdateChain {
    fn events(&self, out: &mut Vec<Self::Event>) {
        if self.first.is_none() {
            out.extend(self.limits.first.iter().copied().map(Ok));
        } else if self.steps.len() < self.limits.depth {
            out.extend(self.limits.steps.iter().copied().map(Err));
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: shared entry: leak the limits so states stay small and comparable
fn start(threshold: u32, first: Vec<NameMask>, steps: Vec<UpdateStep>, depth: usize) -> klaw::Checker<UpdateChain> {
    let limits: &'static UpdateLimits = Box::leak(Box::new(UpdateLimits { threshold, first, steps, depth }));
    klaw::checker(UpdateChain { limits, first: None, steps: vec![] })
}

const NONE: NameMask = 0;
const A: NameMask = 0b00001;
const AB: NameMask = 0b00011;
const BC: NameMask = 0b00110;
const ABC: NameMask = 0b00111;
const ALL: NameMask = 0b11111;

//VC: every way to write an operand
fn structure_steps() -> Vec<UpdateStep> {
    let mut steps = vec![UpdateStep::WithItself];
    for mask in [NONE, A, AB, BC, ABC, ALL] {
        steps.extend([UpdateStep::Append(mask), UpdateStep::Prepend(mask)]);
    }
    for first in [NONE, A, BC, ABC] {
        for second in [NONE, A, AB, ABC] {
            steps.extend([UpdateStep::AppendInline(first, second), UpdateStep::AppendGrouped(first, second)]);
        }
    }
    steps
}

//VC: short chains, thresholds 0, 1, 2 and 3
pub fn structure(model: &str) {
    for threshold in [0, 1, 2, 3] {
        let started = Instant::now();
        let mut checker = start(threshold, vec![NONE, A, BC, ABC, ALL], structure_steps(), 2)
            .cover("result is a copy of two non-empty operands", |s, _| s.steps.len() == 1 && s.layer_count() == 1);
        if threshold > 0 {
            checker = checker
                .cover("result is layered", |s, _| s.layer_count() == 2)
                .cover("right operand is itself layered and reaches a layer", |s, _| {
                    matches!(s.steps[..], [UpdateStep::AppendGrouped(A, A)]) && s.layer_count() == 2
                })
                .cover("more new attributes than base attributes", |s, _| {
                    s.first == Some(A) && matches!(s.steps[..], [UpdateStep::Append(A), UpdateStep::Append(AB)])
                });
        }
        report(&format!("{model} threshold {threshold}"), started, checker.check());
    }
}

//VC: long chains: fill all eight layers, copy, and start layering again
pub fn long_chain(model: &str) {
    let started = Instant::now();
    let steps = vec![UpdateStep::Append(A), UpdateStep::Append(BC), UpdateStep::Append(ABC)];
    let result = start(2, vec![A, ALL], steps, 10)
        .cover("chain is full", |s, _| s.layer_count() == LAYER_MAXIMUM)
        .cover("full chain is copied although the right operand is small", |s, _| {
            s.steps.len() == 8 && s.steps.iter().all(|step| *step != UpdateStep::Append(ABC)) && s.layer_count() == 1
        })
        .cover("layered again after the copy", |s, _| {
            s.steps.len() == 10 && s.steps.iter().all(|step| *step != UpdateStep::Append(ABC)) && s.layer_count() == 3
        })
        .check();
    report(model, started, result);

    //VC: small enough to be layered onto itself, so two full eight-layer operands meet in one merge
    let started = Instant::now();
    let steps = vec![UpdateStep::Append(A), UpdateStep::Append(BC), UpdateStep::Prepend(A), UpdateStep::WithItself];
    let result = start(3, vec![ABC], steps, 8)
        .cover("full chain merged with itself", |s, _| {
            s.steps.len() == 8 && s.steps[7] == UpdateStep::WithItself && {
                let mut before = s.clone();
                before.steps.pop();
                before.layer_count() == LAYER_MAXIMUM
            }
        })
        .check();
    report(&format!("{model} with itself"), started, result);
}

//VC: every short chain of three steps; about a minute, so only run by name
pub fn structure_three_steps(model: &str) {
    let started = Instant::now();
    let result = start(2, vec![NONE, A, BC, ABC, ALL], structure_steps(), 3)
        .cover("result is layered", |s, _| s.layer_count() == 4)
        .check();
    report(model, started, result);
}

//VC: `length` consecutive names starting at `start`
fn range(start: u32, length: u32) -> NameMask {
    ((1u64 << length) - 1) << start
}

//VC: the shipped default of 16, probed at 15, 16 and 17 attributes with different overlaps and base sizes
pub fn default_threshold(model: &str) {
    let started = Instant::now();
    let mut steps = vec![UpdateStep::WithItself];
    for length in [1, 15, 16, 17] {
        for offset in [0, 1, 8, 30] {
            steps.extend([UpdateStep::Append(range(offset, length)), UpdateStep::Prepend(range(offset, length))]);
        }
    }
    //VC: 8 + 8 distinct names stay within the threshold as one layered operand, 8 + 9 do not
    steps.extend([
        UpdateStep::AppendGrouped(range(0, 8), range(8, 8)),
        UpdateStep::AppendGrouped(range(0, 8), range(8, 9)),
        UpdateStep::AppendGrouped(range(0, 16), range(0, 16)),
    ]);
    let first = vec![range(0, 1), range(0, 15), range(0, 16), range(0, 17), range(5, 40)];
    let result = start(DEFAULT_THRESHOLD, first, steps, 2)
        .cover("16 attributes are layered", |s, _| {
            s.first == Some(range(0, 17)) && s.steps == [UpdateStep::Append(range(0, 16))] && s.layer_count() == 2
        })
        .cover("17 attributes are copied", |s, _| {
            s.first == Some(range(0, 17)) && s.steps == [UpdateStep::Append(range(0, 17))] && s.layer_count() == 1
        })
        .check();
    report(model, started, result);
}

//VC: one expression with up to 41 operands, which outgrows the 16 inline slots of the update queue
pub fn inline_chain(model: &str) {
    let started = Instant::now();
    let mut length = 0u32;
    for operand_count in 1..=41u32 {
        for left_nested in [false, true] {
            for threshold in [0, 2, DEFAULT_THRESHOLD] {
                let mut writer = SourceWriter { text: "let s =".to_string(), line: 1 };
                if left_nested {
                    writer.text.push_str(&" (".repeat(operand_count as usize));
                }
                let mut expected = ExpectedSet { attrs: BTreeMap::new(), layer_count: 1 };
                for operand in 0..operand_count {
                    if operand > 0 {
                        writer.text.push_str(" //");
                    }
                    let right = writer.literal(range(operand % 7, 1 + operand % 3));
                    expected = expected.update(&right, threshold);
                    if left_nested {
                        writer.text.push(')');
                    }
                }
                let source = format!("{}; in [ s [ (s == {}) ] ]", writer.text, expected.literal());
                let actual = ffi::evaluate_update(&source, threshold).unwrap();
                assert_eq!(actual.checks, "[ true ]", "{source}");
                assert_eq!(actual.layer_count, expected.layer_count, "{source}");
                assert_eq!(actual.size as usize, expected.attrs.len(), "{source}");
                length += 1;
            }
        }
    }
    println!("PASS {model} in {:.1?}: {length} expressions, up to 41 operands (plain loop, not klaw)", started.elapsed());
}
