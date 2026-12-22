use crate::{ffi, report};
use klaw::{Disabled, Explore, Machine};
use std::time::Instant;

const END: u32 = 99;
const FLAG: u32 = 98;

//VC: opcodes of run_iterator_script; the low bit selects the register
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Operation {
    Reset = 0,
    PreIncrement = 1,
    PostIncrement = 2,
    CopyAssign = 3,
    CopyConstruct = 4,
    MoveRoundTrip = 5,
    Compare = 6,
    AdvanceDiscardedCopy = 7,
    StandardWalk = 8,
    Swap = 9,
}

type Opcode = (Operation, usize);

//VC: value id encodes (layer, name) so that a wrong override is visible
fn value_id(layer: usize, name: u32) -> u32 {
    layer as u32 * 10 + name + 1
}

//VC: flatten layer bitmasks into the shape the shim wants
fn flatten(layers: &[u8]) -> (Vec<ffi::AttrPlain>, Vec<u32>) {
    let mut attrs = Vec::new();
    let mut lengths = Vec::new();
    for (layer, mask) in layers.iter().enumerate() {
        //VC: descending insertion order, so Bindings::sort has work to do
        for name in (0..8).rev().filter(|name| mask & (1 << name) != 0) {
            attrs.push(ffi::AttrPlain { name, value: value_id(layer, name) });
        }
        lengths.push(mask.count_ones());
    }
    (attrs, lengths)
}

//VC: the manual's `//` rule: every name once, ascending, taken from the last layer that defines it
fn merged(layers: &[u8]) -> Vec<(u32, u32)> {
    (0..8)
        .filter_map(|name| {
            let winner = (0..layers.len()).rev().find(|layer| layers[*layer] & (1 << name) != 0)?;
            Some((name, value_id(winner, name)))
        })
        .collect()
}

//VC: an ideal forward iterator is just an index into the merged list
fn expected_observations(list: &[(u32, u32)], script: &[Opcode]) -> Vec<(u32, u32)> {
    let mut seen = Vec::new();
    let mut position = [0usize; 2];
    let at = |index: usize| list.get(index).copied().unwrap_or((END, 0));
    let flag = |value: bool| (FLAG, value as u32);
    for (operation, register) in script.iter().copied() {
        let other = 1 - register;
        match operation {
            Operation::Reset => position = [0, 0],
            Operation::PreIncrement => {
                position[register] += 1;
                seen.extend([flag(true), at(position[register])]);
            }
            Operation::PostIncrement => {
                let old = at(position[register]);
                position[register] += 1;
                seen.extend([old, flag(true), at(position[register])]);
            }
            Operation::CopyAssign | Operation::CopyConstruct => position[other] = position[register],
            Operation::MoveRoundTrip => {}
            Operation::Compare => {
                let equal = position[0] == position[1];
                let ended = position[register] == list.len();
                seen.extend([flag(equal), flag(equal), flag(ended), flag(ended)]);
            }
            Operation::AdvanceDiscardedCopy => {
                seen.extend([at(position[register]), at(position[register] + 1), at(position[register])])
            }
            Operation::StandardWalk => seen.extend([flag(true); 3]),
            Operation::Swap => position.swap(0, 1),
        }
    }
    seen
}

//VC: run the script on the real iterator and compare every observation with the ideal one
fn script_agrees(layers: &[u8], script: &[Opcode]) -> bool {
    let (attrs, lengths) = flatten(layers);
    let bytes: Vec<u8> = script.iter().map(|(operation, register)| *operation as u8 * 2 + *register as u8).collect();
    let actual = ffi::run_iterator_script(&attrs, &lengths, &bytes);
    let expected = expected_observations(&merged(layers), script);
    actual.len() == expected.len() && actual.iter().zip(&expected).all(|(a, e)| (a.name, a.value) == *e)
}

//VC: fork the iterator at every position, then advance fork and original separately and interleaved
fn fork_everywhere(size: usize) -> Vec<Opcode> {
    use Operation::*;
    let mut script = vec![(StandardWalk, 0)];
    for fork in 0..=size {
        script.push((Reset, 0));
        script.extend((0..fork).map(|step| (if step % 2 == 0 { PreIncrement } else { PostIncrement }, 0)));
        script.extend([(CopyAssign, 0), (Compare, 0)]);
        script.extend((fork..size).flat_map(|_| [(AdvanceDiscardedCopy, 1), (PostIncrement, 1), (Compare, 1)]));
        script.extend([(MoveRoundTrip, 1), (CopyConstruct, 0), (Compare, 0), (MoveRoundTrip, 0)]);
        script.extend((fork..size).flat_map(|_| [(PreIncrement, 1), (Compare, 0), (PostIncrement, 0), (Compare, 0)]));
    }
    script
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct ShapeLimits {
    masks: Vec<u8>,
    layer_limit: usize,
    //VC: additionally try every combination of two more layers on top, checking plain iteration and size
    check_two_more: bool,
}

//VC: a stack of layers, each a bitmask of the names it defines; index 0 is the bottom
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Shape {
    limits: &'static ShapeLimits,
    layers: Vec<u8>,
}

//VC: plain iteration to the end, plus the cached size
fn iteration_and_size_agree(layers: &[u8]) -> Result<(), &'static str> {
    let size = merged(layers).len();
    let mut script = vec![(Operation::StandardWalk, 0), (Operation::AdvanceDiscardedCopy, 0)];
    if size == 0 {
        script.pop();
    }
    script.extend(vec![(Operation::PreIncrement, 0); size]);
    if !script_agrees(layers, &script) {
        return Err("IterationMatchesMergedLayers");
    }
    let (attrs, lengths) = flatten(layers);
    if ffi::bindings_size(&attrs, &lengths) as usize != size {
        return Err("SizeCountsUniqueNames");
    }
    Ok(())
}

impl Machine for Shape {
    type Event = u8;
    type Output = ();

    fn step(&mut self, mask: u8, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.layers.len() == self.limits.layer_limit {
            return Err(Disabled);
        }
        self.layers.push(mask);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        if self.layers.is_empty() {
            return Ok(());
        }
        if self.limits.check_two_more {
            iteration_and_size_agree(&self.layers)?;
            if self.layers.len() == self.limits.layer_limit {
                for first in &self.limits.masks {
                    for second in &self.limits.masks {
                        let mut layers = self.layers.clone();
                        layers.extend([*first, *second]);
                        iteration_and_size_agree(&layers)?;
                    }
                }
            }
            return Ok(());
        }
        iteration_and_size_agree(&self.layers)?;
        if !script_agrees(&self.layers, &fork_everywhere(merged(&self.layers).len())) {
            return Err("ForkedIteratorsAreIndependent");
        }
        Ok(())
    }
}

impl Explore for Shape {
    fn events(&self, out: &mut Vec<u8>) {
        if self.layers.len() < self.limits.layer_limit {
            out.extend(&self.limits.masks);
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: explore every shape within the limits
fn check_shapes(model: &str, masks: Vec<u8>, layer_limit: usize, check_two_more: bool) {
    let limits: &'static ShapeLimits = Box::leak(Box::new(ShapeLimits { masks, layer_limit, check_two_more }));
    let started = Instant::now();
    let non_empty = |state: &Shape| state.layers.iter().filter(|mask| **mask != 0).count();
    let result = klaw::checker(Shape { limits, layers: vec![] })
        .cover("deepest chain, every layer non-empty", move |s, _| non_empty(s) == limits.layer_limit)
        .cover("deepest chain, every layer empty", move |s, _| s.layers.len() == limits.layer_limit && non_empty(s) == 0)
        .cover("empty bottom, middle and top, others non-empty", move |s, _| {
            let depth = s.layers.len();
            depth >= 3 && s.layers[0] == 0 && s.layers[depth - 1] == 0 && non_empty(s) == depth - 2
        })
        .cover("single non-empty layer under empty ones", move |s, _| {
            s.layers.len() >= 3 && s.layers[0] != 0 && non_empty(s) == 1
        })
        .cover("same name in every layer of the deepest chain", |s, _| {
            s.layers.len() == s.limits.layer_limit && s.layers.iter().fold(255, |all, mask| all & mask) != 0
        })
        .check();
    report(model, started, result);
}

pub fn two_names_eight_layers(model: &str) {
    check_shapes(model, (0..4).collect(), 8, false);
}

pub fn three_names_five_layers(model: &str) {
    check_shapes(model, (0..8).collect(), 5, false);
}

pub fn five_names_three_layers(model: &str) {
    check_shapes(model, (0..32).collect(), 3, false);
}

//VC: at most one name out of four per layer, which reaches every order in which eight one-element cursors can run dry
pub fn single_attributes_eight_layers(model: &str) {
    check_shapes(model, vec![0, 1, 2, 4, 8], 8, false);
}

pub fn three_names_eight_layers(model: &str) {
    check_shapes(model, (0..8).collect(), 6, true);
}

const SCRIPT_LIMIT: usize = 5;
const INTERESTING_SHAPES: [&[u8]; 12] = [
    &[0],
    &[0b111],
    &[0b111, 0],
    &[0, 0b111],
    &[0b101, 0, 0b010],
    &[0b111, 0b111],
    &[0b011, 0b110, 0b101],
    &[0, 0b001, 0, 0b110, 0],
    &[1, 1, 1, 1, 1, 1, 1, 0b111],
    &[0b111, 0b110, 0b100, 0b111, 0b110, 0b100, 0b111, 0b110],
    &[0b111; 8],
    &[0b111, 0, 0, 0, 0, 0, 0, 0],
];

//VC: every script of iterator operations on two registers over the interesting shapes.
//VC: the script itself is the state, so two different histories never get merged just because positions match
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct IteratorScript {
    shape: Option<usize>,
    script: Vec<Opcode>,
    position: [usize; 2],
}

#[derive(Clone, Copy, Debug)]
enum ScriptEvent {
    ChooseShape(usize),
    Perform(Opcode),
}

impl Machine for IteratorScript {
    type Event = ScriptEvent;
    type Output = ();

    fn step(&mut self, event: ScriptEvent, _: &mut Vec<()>) -> Result<(), Disabled> {
        match (event, self.shape) {
            (ScriptEvent::ChooseShape(shape), None) => self.shape = Some(shape),
            (ScriptEvent::Perform((operation, register)), Some(shape)) => {
                let size = merged(INTERESTING_SHAPES[shape]).len();
                let moves = matches!(operation, Operation::PreIncrement | Operation::PostIncrement);
                //VC: incrementing or reading the end iterator is forbidden to callers
                if self.script.len() == SCRIPT_LIMIT || (moves && self.position[register] == size) {
                    return Err(Disabled);
                }
                match operation {
                    Operation::CopyAssign | Operation::CopyConstruct => {
                        self.position[1 - register] = self.position[register]
                    }
                    Operation::Swap => self.position.swap(0, 1),
                    _ if moves => self.position[register] += 1,
                    _ => {}
                }
                self.script.push((operation, register));
            }
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let Some(shape) = self.shape else { return Ok(()) };
        let layers = INTERESTING_SHAPES[shape];
        let size = merged(layers).len();
        let mut script = self.script.clone();
        //VC: finish both registers, so a corrupted heap shows up even if the script stopped early
        for register in [0, 1] {
            script.push((Operation::Compare, register));
            script.extend(vec![(Operation::PreIncrement, register); size - self.position[register]]);
        }
        script.push((Operation::Compare, 0));
        if script_agrees(layers, &script) { Ok(()) } else { Err("IteratorBehavesLikeAnIndex") }
    }
}

impl Explore for IteratorScript {
    fn events(&self, out: &mut Vec<ScriptEvent>) {
        use Operation::*;
        if self.shape.is_none() {
            return out.extend((0..INTERESTING_SHAPES.len()).map(ScriptEvent::ChooseShape));
        }
        for register in [0, 1] {
            for operation in [PreIncrement, PostIncrement, CopyAssign, CopyConstruct, MoveRoundTrip] {
                out.push(ScriptEvent::Perform((operation, register)));
            }
        }
        out.push(ScriptEvent::Perform((Swap, 0)));
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

pub fn iterator_scripts(model: &str) {
    let started = Instant::now();
    let result = klaw::checker(IteratorScript { shape: None, script: vec![], position: [0, 0] })
        .cover("fork midway on eight layers, then both advance", |s, _| {
            use Operation::*;
            s.shape == Some(10)
                && matches!(s.script[..], [(PreIncrement, 0), (CopyAssign, 0), (PostIncrement, 0), (PreIncrement, 1), ..])
        })
        .cover("one register at end, the other behind", |s, _| {
            s.shape == Some(8) && s.position == [3, 1]
        })
        .check();
    report(model, started, result);
}
