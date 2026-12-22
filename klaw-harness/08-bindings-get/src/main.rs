use ffi::EventKind;
use klaw::{Disabled, Explore, Machine};
use std::collections::BTreeSet;
use std::fmt;

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct EntryPlain {
        name: u32,
        id: u32,
    }
    #[derive(Clone, Debug)]
    struct LayerPlain {
        capacity: u32,
        names: Vec<u32>,
    }
    #[derive(Clone, Debug)]
    struct BuilderPlain {
        capacity: u32,
        layered: bool,
        names: Vec<u32>,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum EventKind {
        New,
        Insert,
        AllocBySymbol,
        AllocByName,
        LayerOnTopOf,
        Grow,
        Finish,
        AlreadySorted,
        AppendAndSort,
    }
    #[derive(Clone, Copy)]
    struct EventPlain {
        kind: EventKind,
        name: u32,
        id: u32,
        capacity: u32,
    }
    #[derive(Clone, Debug)]
    struct LayerReading {
        entries: Vec<EntryPlain>,
    }
    #[derive(Debug)]
    struct Reading {
        finished: bool,
        capacity: u32,
        layered: bool,
        size: u32,
        empty: bool,
        iterated: Vec<EntryPlain>,
        looked_up: Vec<i64>,
        indexed: Vec<EntryPlain>,
        layers: Vec<LayerReading>,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn bindings_apply(chain: &[LayerPlain], builder: &BuilderPlain, event: &EventPlain) -> Reading;
        fn bindings_apply_in_child(chain: &[LayerPlain], builder: &BuilderPlain, event: &EventPlain) -> i32;
    }
}

//VC: id of the value that the current event inserts
const NEW_ID: u32 = 200;
//VC: names 0 and NAME_TOTAL - 1 sort below and above every inserted name and are never inserted
const NAME_TOTAL: u32 = 8;
const SIGABRT: i32 = 6;

impl fmt::Debug for ffi::EventPlain {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            EventKind::New => write!(out, "New(capacity {})", self.capacity),
            EventKind::Grow => write!(out, "Grow(capacity {})", self.capacity),
            EventKind::Insert | EventKind::AllocBySymbol | EventKind::AllocByName | EventKind::AppendAndSort => {
                write!(out, "{:?}(n{})", self.kind, self.name)
            }
            _ => write!(out, "{:?}", self.kind),
        }
    }
}

//VC: which caller obligations are assumed, and how large the model is
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Scope {
    name_count: u32,
    entry_limit: usize,
    capacity_minimum: u32,
    capacity_limit: u32,
    grow_limit: u32,
    layer_limit: usize,
    assume_unique_names: bool,
    assume_sorted_for_already_sorted: bool,
    assume_no_grow_after_layering: bool,
    //VC: events that may be offered without capacity; each runs in a forked child and must be refused
    beyond_capacity: BeyondCapacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BeyondCapacity {
    Never,
    InsertAndGrow,
    Alloc,
    AppendAndSort,
    LayerOnTopOfWithoutStorage,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Layer {
    capacity: u32,
    names: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Builder {
    capacity: u32,
    layered: bool,
    names: Vec<u32>,
}

//VC: plain-data image of the C++ objects; `broken` latches the first rule an event violated
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BindingsLife {
    scope: Scope,
    chain: Vec<Layer>,
    builder: Option<Builder>,
    refused: bool,
    broken: Option<&'static str>,
}

//VC: the oracle for a finished chain: each layer is a list of (name, id), bottom first
struct ExpectedSet {
    layers: Vec<Vec<ffi::EntryPlain>>,
}

impl ExpectedSet {
    //VC: `a // b` semantics: the topmost layer that defines the name decides; duplicates in it leave a choice
    fn candidates(&self, name: u32) -> Vec<u32> {
        let deciding = self.layers.iter().rev().find(|layer| layer.iter().any(|entry| entry.name == name));
        deciding.into_iter().flatten().filter(|entry| entry.name == name).map(|entry| entry.id).collect()
    }

    fn distinct_names(&self) -> BTreeSet<u32> {
        self.layers.iter().flatten().map(|entry| entry.name).collect()
    }

    fn has_duplicates(&self) -> bool {
        self.layers.iter().any(|layer| layer.iter().map(|entry| entry.name).collect::<BTreeSet<_>>().len() != layer.len())
    }

    //VC: compare every observation with the set the events describe
    fn check(&self, reading: &ffi::Reading, unique_size: bool) -> Result<(), &'static str> {
        let names = self.distinct_names();
        for name in 0..NAME_TOTAL {
            let candidates = self.candidates(name);
            let found = reading.looked_up[name as usize];
            if candidates.is_empty() != (found == -1) {
                return Err("LookupFindsExactlyTheInsertedNames");
            }
            if found != -1 && !candidates.contains(&(found as u32)) {
                return Err("LookupPrefersTheTopLayer");
            }
            let iterated = reading.iterated.iter().find(|entry| entry.name == name).map_or(-1, |entry| entry.id as i64);
            if iterated != found {
                return Err("LookupAgreesWithIteration");
            }
        }
        if reading.empty != names.is_empty() {
            return Err("EmptyMeansNoNames");
        }
        //VC: mapAttrs and others allocate size() slots and fill them by iterating, partly through the unchecked alloc()
        if reading.iterated.len() > reading.size as usize {
            return Err("SizeCoversIteration");
        }
        if (unique_size || !self.has_duplicates()) && reading.size as usize != names.len() {
            return Err("SizeCountsDistinctNames");
        }
        if reading.layered != (self.layers.len() > 1) {
            return Err("LayeredOnlyWithABase");
        }
        if !reading.layered && reading.indexed != reading.iterated {
            return Err("IndexAgreesWithIteration");
        }
        if !reading.iterated.is_sorted_by_key(|entry| entry.name) {
            return Err("IterationIsSorted");
        }
        if reading.layers.len() != self.layers.len() {
            return Err("LayerCount");
        }
        for (actual, expected) in reading.layers.iter().rev().zip(&self.layers) {
            let mut actual_sorted = actual.entries.clone();
            let mut expected_sorted = expected.clone();
            actual_sorted.sort();
            expected_sorted.sort();
            if actual_sorted != expected_sorted {
                return Err("LayerKeepsItsOwnEntries");
            }
            if !actual.entries.is_sorted_by_key(|entry| entry.name) {
                return Err("LayerIsSorted");
            }
        }
        Ok(())
    }
}

impl BindingsLife {
    fn new(scope: Scope) -> Self {
        Self { scope, chain: vec![], builder: None, refused: false, broken: None }
    }

    fn has_storage(&self, kind: EventKind) -> bool {
        match (&self.builder, kind) {
            (Some(builder), EventKind::LayerOnTopOf) => builder.capacity > 0,
            (Some(builder), _) => builder.names.len() < builder.capacity as usize,
            (None, _) => self.chain.last().is_some_and(|layer| layer.names.len() < layer.capacity as usize),
        }
    }

    //VC: Ok(true) = apply normally, Ok(false) = there is no room, so nix must refuse it
    fn admit(&self, event: &ffi::EventPlain) -> Result<bool, Disabled> {
        let scope = &self.scope;
        let probed = |kind| if scope.beyond_capacity == kind { Ok(false) } else { Err(Disabled) };
        match (event.kind, &self.builder) {
            (EventKind::New, None) if self.chain.len() < scope.layer_limit => Ok(true),
            (EventKind::AppendAndSort, None) => {
                let [layer] = &self.chain[..] else { return Err(Disabled) };
                if layer.names.len() == scope.entry_limit {
                    return Err(Disabled);
                }
                if scope.assume_unique_names && layer.names.contains(&event.name) {
                    return Err(Disabled);
                }
                if self.has_storage(event.kind) { Ok(true) } else { probed(BeyondCapacity::AppendAndSort) }
            }
            (EventKind::Insert | EventKind::AllocBySymbol | EventKind::AllocByName, Some(builder)) => {
                if builder.names.len() == scope.entry_limit {
                    return Err(Disabled);
                }
                if scope.assume_unique_names && builder.names.contains(&event.name) {
                    return Err(Disabled);
                }
                if self.has_storage(event.kind) {
                    Ok(true)
                } else if event.kind == EventKind::Insert {
                    probed(BeyondCapacity::InsertAndGrow)
                } else {
                    probed(BeyondCapacity::Alloc)
                }
            }
            (EventKind::LayerOnTopOf, Some(builder)) if !builder.layered && !self.chain.is_empty() => {
                if self.has_storage(event.kind) { Ok(true) } else { probed(BeyondCapacity::LayerOnTopOfWithoutStorage) }
            }
            (EventKind::Grow, Some(builder)) => {
                if builder.layered && scope.assume_no_grow_after_layering {
                    return Err(Disabled);
                }
                if event.capacity as usize >= builder.names.len() {
                    Ok(true)
                } else {
                    probed(BeyondCapacity::InsertAndGrow)
                }
            }
            (EventKind::Finish, Some(_)) => Ok(true),
            (EventKind::AlreadySorted, Some(builder)) => {
                if scope.assume_sorted_for_already_sorted && !builder.names.is_sorted() { Err(Disabled) } else { Ok(true) }
            }
            _ => Err(Disabled),
        }
    }

    //VC: the finished layers with the ids that the shim gives them
    fn chain_entries(&self) -> Vec<Vec<ffi::EntryPlain>> {
        let numbered = |(layer_index, layer): (usize, &Layer)| {
            let entry = |(position, name): (usize, &u32)| ffi::EntryPlain {
                name: *name,
                id: (layer_index * 10 + position + 1) as u32,
            };
            layer.names.iter().enumerate().map(entry).collect()
        };
        self.chain.iter().enumerate().map(numbered).collect()
    }

    //VC: apply the event to the plain image, returning the rule the C++ observation breaks, if any
    fn apply_and_compare(&mut self, event: &ffi::EventPlain, reading: &ffi::Reading) -> Result<(), &'static str> {
        let mut finished_entries = self.chain_entries();
        let new_entry = ffi::EntryPlain { name: event.name, id: NEW_ID };
        let mut builder_entries: Vec<ffi::EntryPlain> = self
            .builder
            .iter()
            .flat_map(|builder| builder.names.iter().enumerate())
            .map(|(position, name)| ffi::EntryPlain { name: *name, id: 101 + position as u32 })
            .collect();
        match event.kind {
            EventKind::New => {
                //VC: spare room no longer matters; a layered builder needs storage of its own even when it stays empty
                for (layer_index, layer) in self.chain.iter_mut().enumerate() {
                    layer.capacity = (layer.names.len() as u32).max(layer_index.min(1) as u32);
                }
                self.builder = Some(Builder { capacity: event.capacity, layered: false, names: vec![] });
            }
            EventKind::AppendAndSort => {
                self.chain[0].names.push(event.name);
                finished_entries[0].push(new_entry);
            }
            EventKind::Finish | EventKind::AlreadySorted => {
                let builder = self.builder.take().unwrap();
                if !builder.layered {
                    self.chain.clear();
                    finished_entries.clear();
                }
                let keep_spare = self.chain.is_empty();
                let capacity = if keep_spare { builder.capacity } else { builder.names.len().max(1) as u32 };
                self.chain.push(Layer { capacity, names: builder.names });
                finished_entries.push(builder_entries.clone());
            }
            _ => {
                let builder = self.builder.as_mut().unwrap();
                match event.kind {
                    EventKind::LayerOnTopOf => builder.layered = true,
                    EventKind::Grow => builder.capacity = event.capacity,
                    _ => {
                        builder.names.push(event.name);
                        builder_entries.push(new_entry);
                    }
                }
            }
        }
        let Some(builder) = &self.builder else {
            let exact_size_despite_duplicates = !self.scope.assume_unique_names && self.scope.name_count == 1;
            return ExpectedSet { layers: finished_entries }.check(reading, exact_size_despite_duplicates);
        };
        if reading.finished {
            return Err("BuilderStaysOpen");
        }
        if reading.capacity != builder.capacity {
            return Err("CapacityIsWhatWasAskedFor");
        }
        if reading.layered != builder.layered {
            return Err("BuilderKeepsItsBase");
        }
        //VC: ExprAttrs::eval indexes the unfinished builder by displacement, also after grow()
        if reading.layers[0].entries != builder_entries {
            return Err("BuilderKeepsInsertionOrder");
        }
        Ok(())
    }
}

impl Machine for BindingsLife {
    type Event = ffi::EventPlain;
    type Output = ();

    fn step(&mut self, event: ffi::EventPlain, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.refused || self.broken.is_some() {
            return Err(Disabled);
        }
        let has_room = self.admit(&event)?;
        let chain: Vec<ffi::LayerPlain> =
            self.chain.iter().map(|layer| ffi::LayerPlain { capacity: layer.capacity, names: layer.names.clone() }).collect();
        let builder = match &self.builder {
            Some(builder) => {
                ffi::BuilderPlain { capacity: builder.capacity, layered: builder.layered, names: builder.names.clone() }
            }
            None => ffi::BuilderPlain { capacity: 0, layered: false, names: vec![] },
        };
        if has_room {
            let reading = ffi::bindings_apply(&chain, &builder, &event);
            self.broken = self.apply_and_compare(&event, &reading).err();
        } else {
            match ffi::bindings_apply_in_child(&chain, &builder, &event) {
                0 => self.broken = Some("WritePastCapacityIsRefused (completed silently)"),
                SIGABRT => self.refused = true,
                _ => self.broken = Some("WritePastCapacityIsRefused (memory fault)"),
            }
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        self.broken.map_or(Ok(()), Err)
    }
}

impl Explore for BindingsLife {
    fn events(&self, out: &mut Vec<ffi::EventPlain>) {
        let plain = |kind, name, capacity| ffi::EventPlain { kind, name, id: NEW_ID, capacity };
        out.extend((self.scope.capacity_minimum..=self.scope.capacity_limit).map(|capacity| plain(EventKind::New, 1, capacity)));
        for name in 1..=self.scope.name_count {
            for kind in [EventKind::Insert, EventKind::AllocBySymbol, EventKind::AllocByName, EventKind::AppendAndSort] {
                out.push(plain(kind, name, 0));
            }
        }
        out.push(plain(EventKind::LayerOnTopOf, 1, 0));
        out.extend((self.scope.capacity_minimum..=self.scope.grow_limit).map(|capacity| plain(EventKind::Grow, 1, capacity)));
        out.push(plain(EventKind::Finish, 1, 0));
        out.push(plain(EventKind::AlreadySorted, 1, 0));
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: a layer shares a name with the layers below it
fn overlaps(state: &BindingsLife, layer: usize) -> bool {
    state.chain[..layer].iter().any(|below| below.names.iter().any(|name| state.chain[layer].names.contains(name)))
}

//VC: print the verdict; `expected` names the rule that must fail, or None for a pass
fn report(title: &str, model: BindingsLife, expected: Option<&str>, with_goals: bool) -> bool {
    let started = std::time::Instant::now();
    let base_size = |state: &BindingsLife, layer: usize| {
        state.chain[..layer].iter().flat_map(|below| below.names.clone()).collect::<BTreeSet<_>>().len()
    };
    let result = if with_goals {
        klaw::checker(model)
            .cover("finishSize by set_intersection, with a duplicate", move |state, _| {
                state.chain.len() > 1 && overlaps(state, 1) && state.chain[1].names.len() > base_size(state, 1)
            })
            .cover("finishSize by binary search, with a duplicate", move |state, _| {
                state.chain.len() > 1 && overlaps(state, 1) && state.chain[1].names.len() <= base_size(state, 1)
            })
            .cover("three layers, override through the middle", |state, _| state.chain.len() == 3 && overlaps(state, 2) && overlaps(state, 1))
            .cover("empty layer over a base", |state, _| state.chain.len() > 1 && state.chain[1].names.is_empty())
            .cover("unsorted insertion then finish", |state, _| state.chain.first().is_some_and(|layer| !layer.names.is_sorted()))
            .cover("builder larger than New allows, so it grew", |state, _| state.builder.as_ref().is_some_and(|builder| builder.capacity > 3 && builder.names.len() > 1))
            .cover("capacity 0", |state, _| state.chain.first().is_some_and(|layer| layer.capacity == 0))
            .cover("filled to exactly the capacity", |state, _| state.builder.as_ref().is_some_and(|builder| builder.names.len() == 3 && builder.capacity == 3))
            .check()
            .map(|covered| {
                for witness in &covered.witnesses {
                    println!("    reached: {:55} {:?}", witness.name, witness.path.events);
                }
                covered.stats
            })
            .map_err(|error| (error.rule(), error.to_string()))
    } else {
        klaw::checker(model).check().map_err(|error| {
            let events = error.violation().map(|violation| format!("    after {:?}", violation.trace.events));
            (error.rule(), events.unwrap_or_else(|| error.to_string()))
        })
    };
    let as_expected = match (&result, expected) {
        (Ok(_), None) => true,
        (Err((Some(rule), _)), Some(wanted)) => rule.starts_with(wanted),
        _ => false,
    };
    println!("{} {title} [{:?}]", if as_expected { "as expected:" } else { "UNEXPECTED: " }, started.elapsed());
    match result {
        Ok(stats) => println!("    PASS {stats:?}"),
        Err((rule, text)) => println!("    FAIL {rule:?}\n{text}"),
    }
    as_expected
}

fn main() {
    ffi::nix_init();
    let base = Scope {
        name_count: 3,
        entry_limit: 3,
        capacity_minimum: 0,
        capacity_limit: 3,
        grow_limit: 4,
        layer_limit: 3,
        assume_unique_names: true,
        assume_sorted_for_already_sorted: true,
        assume_no_grow_after_layering: true,
        beyond_capacity: BeyondCapacity::Never,
    };
    let small = Scope { name_count: 2, entry_limit: 2, capacity_limit: 1, grow_limit: 2, layer_limit: 2, ..base };
    let runs: Vec<(&str, Scope, Option<&str>, bool)> = vec![
        ("unique names, all caller obligations kept", base, None, true),
        ("duplicate names allowed", Scope { assume_unique_names: false, ..base }, None, true),
        ("six layers of up to two names", Scope { name_count: 2, entry_limit: 2, capacity_limit: 2, grow_limit: 0, layer_limit: 6, ..base }, None, false),
        ("eight layers of up to one name", Scope { name_count: 2, entry_limit: 1, capacity_limit: 1, grow_limit: 0, layer_limit: 8, ..base }, None, false),
        ("insert and grow past capacity", Scope { beyond_capacity: BeyondCapacity::InsertAndGrow, ..small }, None, false),
        ("alloc past capacity", Scope { beyond_capacity: BeyondCapacity::Alloc, ..small }, Some("WritePastCapacityIsRefused"), false),
        ("alloc past capacity, capacity not 0", Scope { beyond_capacity: BeyondCapacity::Alloc, capacity_minimum: 1, ..small }, Some("WritePastCapacityIsRefused (completed silently)"), false),
        ("append to finished past capacity", Scope { beyond_capacity: BeyondCapacity::AppendAndSort, ..small }, Some("WritePastCapacityIsRefused"), false),
        ("layerOnTopOf with capacity 0", Scope { beyond_capacity: BeyondCapacity::LayerOnTopOfWithoutStorage, ..small }, Some("WritePastCapacityIsRefused"), false),
        ("alreadySorted on unsorted entries", Scope { assume_sorted_for_already_sorted: false, ..small_with_room(small) }, Some("Lookup"), false),
        ("grow after layerOnTopOf", Scope { assume_no_grow_after_layering: false, ..small_with_room(small) }, Some("Builder"), false),
        ("one name twice in one layer, exact size", Scope { name_count: 1, assume_unique_names: false, ..small_with_room(small) }, Some("SizeCountsDistinctNames"), false),
    ];
    let only = std::env::args().nth(1);
    let mut all_as_expected = true;
    if only.is_none() {
        let audited = klaw::checker(BindingsLife::new(Scope { assume_unique_names: false, ..small_with_room(small) })).audit().check();
        println!("audit of the model on the small scope: {:?}", audited.map_err(|error| error.to_string()));
    }
    for (title, scope, expected, with_goals) in runs {
        if only.as_ref().is_some_and(|filter| !title.contains(filter.as_str())) {
            continue;
        }
        all_as_expected &= report(title, BindingsLife::new(scope), expected, with_goals);
    }
    std::process::exit(if all_as_expected { 0 } else { 1 });
}

fn small_with_room(small: Scope) -> Scope {
    Scope { capacity_limit: 2, ..small }
}
