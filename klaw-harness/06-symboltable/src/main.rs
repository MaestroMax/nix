use klaw::{Disabled, Explore, Machine};
use std::cell::RefCell;
use std::collections::HashMap;

#[cxx::bridge]
mod ffi {
    //VC: raw observations of one replay; every judgement is made on the Rust side
    #[derive(Clone, Debug, Default)]
    struct TableReport {
        static_count: u32,
        prefilled_count: u32,
        prefill_mismatches: u32,
        prefill_total_size: u64,
        rejections: u32,
        ids: Vec<u32>,
        resolved_bytes: Vec<u8>,
        resolved_lengths: Vec<u32>,
        address_stable: Vec<bool>,
        nul_terminated: Vec<bool>,
        reported_empty: Vec<bool>,
        size_matches_view: Vec<bool>,
        converts_back: Vec<bool>,
        resolve_mismatches: u32,
        size: u32,
        hash_table_size: u64,
        hash_table_grew: bool,
        total_size: u64,
        static_bytes: Vec<u8>,
        static_lengths: Vec<u32>,
        dumped_bytes: Vec<u8>,
        dumped_lengths: Vec<u32>,
        dump_count: u32,
    }
    #[derive(Clone, Debug, Default)]
    struct VectorReport {
        size: u32,
        indices: Vec<u32>,
        read_back: Vec<u64>,
        visited: Vec<u64>,
        unconstructed_visits: u32,
        address_stable: bool,
        never_destroyed: u32,
        bad_destructions: u32,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn hash_growth_threshold() -> u32;
        fn string_hash(text: &[u8]) -> u64;
        fn table_replay(with_static_symbols: bool, prefilled_size: u32, bytes: &[u8], lengths: &[u32]) -> TableReport;
        fn prefill_name(index: u32) -> Vec<u8>;
        fn static_symbols_report() -> TableReport;
        fn table_replay_with_rejected_string(rejected_at: u32, bytes: &[u8], lengths: &[u32]) -> TableReport;
        fn vector_replay(shape: u32, values: &[u8]) -> VectorReport;
    }
}

//VC: ChunkedVector chunk size used by SymbolTable (symbol-table.hh, SymbolStr::chunkSize)
const SYMBOL_CHUNK_SIZE: u32 = 65536;
//VC: preallocated symbols in StaticEvalSymbols order; ids start at 1 (eval.hh, StaticEvalSymbols::preallocate)
const EXPECTED_STATIC_PREFIX: [&[u8]; 3] = [b"<with>", b"outPath", b"drvPath"];

//VC: two different 16-byte strings with the same 64-bit boost::hash.
//VC: boost xors one independent product per 8-byte block, so swapping blocks and undoing the per-block offset keeps the hash.
fn full_hash_collision() -> (Vec<u8>, Vec<u8>) {
    const BLOCK_OFFSET: u64 = 0x9e37_79b9_7f4a_7c15;
    let (first, second) = (u64::from_le_bytes(*b"collide1"), u64::from_le_bytes(*b"collide2"));
    let original = [first.to_le_bytes(), second.to_le_bytes()].concat();
    let swapped =
        [second.wrapping_add(BLOCK_OFFSET).to_le_bytes(), first.wrapping_sub(BLOCK_OFFSET).to_le_bytes()].concat();
    (original, swapped)
}

//VC: adversarial strings an event can intern
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Text {
    Empty,
    Nul,
    Letter,
    LetterNul,
    LetterNulLetter,
    LetterNulOtherLetter,
    StaticName,
    StaticNamePrefix,
    StaticNameNul,
    InvalidUtf8,
    CollisionLeft,
    CollisionRight,
    LongRun,
    LongRunMinusOne,
    FirstPrefilled,
}

impl Text {
    const ALL: [Text; 15] = [
        Text::Empty,
        Text::Nul,
        Text::Letter,
        Text::LetterNul,
        Text::LetterNulLetter,
        Text::LetterNulOtherLetter,
        Text::StaticName,
        Text::StaticNamePrefix,
        Text::StaticNameNul,
        Text::InvalidUtf8,
        Text::CollisionLeft,
        Text::CollisionRight,
        Text::LongRun,
        Text::LongRunMinusOne,
        Text::FirstPrefilled,
    ];
    //VC: subset for the configurations whose every replay interns about 100000 strings first
    const BOUNDARY: [Text; 8] = [
        Text::Empty,
        Text::LetterNul,
        Text::LetterNulLetter,
        Text::LetterNulOtherLetter,
        Text::StaticName,
        Text::CollisionLeft,
        Text::CollisionRight,
        Text::FirstPrefilled,
    ];

    //VC: the exact bytes handed to SymbolTable::create
    fn bytes(self, environment: Environment) -> Vec<u8> {
        match self {
            Text::Empty => vec![],
            Text::Nul => vec![0],
            Text::Letter => b"a".to_vec(),
            Text::LetterNul => b"a\0".to_vec(),
            Text::LetterNulLetter => b"a\0b".to_vec(),
            Text::LetterNulOtherLetter => b"a\0c".to_vec(),
            Text::StaticName => b"outPath".to_vec(),
            Text::StaticNamePrefix => b"outPat".to_vec(),
            Text::StaticNameNul => b"outPath\0".to_vec(),
            Text::InvalidUtf8 => vec![0xff, 0xfe, 0x80],
            Text::CollisionLeft => full_hash_collision().0,
            Text::CollisionRight => full_hash_collision().1,
            Text::LongRun => vec![b'x'; 65536],
            Text::LongRunMinusOne => vec![b'x'; 65535],
            Text::FirstPrefilled => ffi::prefill_name(environment.static_count()),
        }
    }
}

//VC: what the table already holds before the first event
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Environment {
    EmptyTable,
    StaticSymbols,
    //VC: static symbols plus generated names, one short of the ChunkedVector chunk boundary
    ChunkBoundary,
    //VC: static symbols plus generated names, one short of the point where the hash table must grow
    HashGrowth,
}

impl Environment {
    fn static_count(self) -> u32 {
        if self == Environment::EmptyTable { 0 } else { static_strings().len() as u32 }
    }

    fn prefilled_size(self) -> u32 {
        match self {
            Environment::EmptyTable | Environment::StaticSymbols => 0,
            Environment::ChunkBoundary => SYMBOL_CHUNK_SIZE - 1,
            Environment::HashGrowth => ffi::hash_growth_threshold() - 1,
        }
    }

    fn event_limit(self) -> usize {
        match self {
            Environment::EmptyTable | Environment::StaticSymbols => 4,
            _ => 3,
        }
    }

    fn texts(self) -> &'static [Text] {
        match self {
            Environment::EmptyTable | Environment::StaticSymbols => &Text::ALL,
            _ => &Text::BOUNDARY,
        }
    }
}

//VC: cut a flat byte buffer back into strings
fn split(bytes: &[u8], lengths: &[u32]) -> Vec<Vec<u8>> {
    let mut rest = bytes;
    lengths
        .iter()
        .map(|length| {
            let (head, tail) = rest.split_at(*length as usize);
            rest = tail;
            head.to_vec()
        })
        .collect()
}

//VC: the preallocated strings in id order
fn static_strings() -> Vec<Vec<u8>> {
    thread_local!(static CACHE: RefCell<Option<Vec<Vec<u8>>>> = const { RefCell::new(None) });
    CACHE.with_borrow_mut(|cache| {
        cache
            .get_or_insert_with(|| {
                let report = ffi::static_symbols_report();
                split(&report.static_bytes, &report.static_lengths)
            })
            .clone()
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SymbolTableHistory {
    environment: Environment,
    interned: Vec<Text>,
}

impl SymbolTableHistory {
    //VC: concatenate the sequence into the shape the shim wants
    fn flatten(&self) -> (Vec<Vec<u8>>, Vec<u8>, Vec<u32>) {
        let texts: Vec<Vec<u8>> = self.interned.iter().map(|text| text.bytes(self.environment)).collect();
        let lengths = texts.iter().map(|text| text.len() as u32).collect();
        (texts.clone(), texts.concat(), lengths)
    }

    //VC: the oracle: an interner is a map from byte string to its position in order of first appearance, plus one
    fn oracle(&self, texts: &[Vec<u8>]) -> (Vec<u32>, Vec<Vec<u8>>) {
        let mut ids: HashMap<Vec<u8>, u32> = HashMap::new();
        for (position, text) in static_strings().into_iter().take(self.environment.static_count() as usize).enumerate() {
            ids.insert(text, position as u32 + 1);
        }
        let first_free = self.environment.prefilled_size().max(self.environment.static_count());
        if first_free > self.environment.static_count() {
            let first_prefilled = self.environment.static_count();
            ids.insert(ffi::prefill_name(first_prefilled), first_prefilled + 1);
        }
        let mut added = Vec::new();
        let expected = texts
            .iter()
            .map(|text| {
                *ids.entry(text.clone()).or_insert_with(|| {
                    added.push(text.clone());
                    first_free + added.len() as u32
                })
            })
            .collect();
        (expected, added)
    }
}

//VC: rules shared by the plain table and the table that rejected an oversized string
fn check_report(
    report: &ffi::TableReport, texts: &[Vec<u8>], expected_ids: &[u32], added: &[Vec<u8>],
) -> Result<(), &'static str> {
    if report.ids.contains(&0) {
        return Err("SymbolIsNeverNull");
    }
    for left in 0..texts.len() {
        for right in 0..left {
            if texts[left] == texts[right] && report.ids[left] != report.ids[right] {
                return Err("SameStringSameSymbol");
            }
            if texts[left] != texts[right] && report.ids[left] == report.ids[right] {
                return Err("DifferentStringsDifferentSymbols");
            }
        }
    }
    if report.ids != expected_ids {
        return Err("IdsAreDenseInOrderOfFirstAppearance");
    }
    if split(&report.resolved_bytes, &report.resolved_lengths) != texts {
        return Err("SymbolReadsBackOriginalBytes");
    }
    if report.address_stable.contains(&false) {
        return Err("SymbolStorageNeverMoves");
    }
    if report.nul_terminated.contains(&false) {
        return Err("SymbolTextIsNulTerminated");
    }
    if report.reported_empty.iter().zip(texts).any(|(empty, text)| *empty != text.is_empty()) {
        return Err("EmptyMatchesLength");
    }
    if report.size_matches_view.contains(&false) || report.converts_back.contains(&false) {
        return Err("SymbolStrAgreesWithItself");
    }
    if report.resolve_mismatches != 0 {
        return Err("ResolveMatchesSubscript");
    }
    if report.prefill_mismatches != 0 {
        return Err("EarlierSymbolsAreUndisturbed");
    }
    let expected_size = report.prefilled_count + added.len() as u32;
    if report.size != expected_size || report.hash_table_size != expected_size as u64 {
        return Err("SizeCountsDistinctStrings");
    }
    if report.dump_count != expected_size || split(&report.dumped_bytes, &report.dumped_lengths) != added {
        return Err("DumpListsEveryStringOnceInIdOrder");
    }
    let added_bytes: usize = added.iter().map(Vec::len).sum();
    if report.total_size != report.static_bytes.len() as u64 + report.prefill_total_size + added_bytes as u64 {
        return Err("TotalSizeSumsLengths");
    }
    Ok(())
}

impl Machine for SymbolTableHistory {
    type Event = Text;
    type Output = ();

    fn step(&mut self, text: Text, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.interned.len() == self.environment.event_limit() {
            return Err(Disabled);
        }
        self.interned.push(text);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let (texts, bytes, lengths) = self.flatten();
        let with_static_symbols = self.environment != Environment::EmptyTable;
        let report = ffi::table_replay(with_static_symbols, self.environment.prefilled_size(), &bytes, &lengths);
        if with_static_symbols && split(&report.static_bytes, &report.static_lengths) != static_strings() {
            return Err("StaticSymbolsKeepTheirIds");
        }
        let (expected_ids, added) = self.oracle(&texts);
        if self.environment == Environment::HashGrowth && report.hash_table_grew != (added.len() > 1) {
            return Err("HashTableGrowsWherePredicted");
        }
        check_report(&report, &texts, &expected_ids, &added)
    }
}

impl Explore for SymbolTableHistory {
    fn events(&self, out: &mut Vec<Text>) {
        if self.interned.len() < self.environment.event_limit() {
            out.extend(self.environment.texts());
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: one oversized string is refused at some point of a short sequence; the refusal must leave no trace
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RejectionHistory {
    interned: Vec<Text>,
    rejected_at: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RejectionEvent {
    Intern(Text),
    InternOversized,
}

impl Machine for RejectionHistory {
    type Event = RejectionEvent;
    type Output = ();

    fn step(&mut self, event: RejectionEvent, _: &mut Vec<()>) -> Result<(), Disabled> {
        match event {
            RejectionEvent::Intern(_) if self.interned.len() == 2 => return Err(Disabled),
            RejectionEvent::Intern(text) => self.interned.push(text),
            RejectionEvent::InternOversized if self.rejected_at.is_some() => return Err(Disabled),
            RejectionEvent::InternOversized => self.rejected_at = Some(self.interned.len()),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let Some(rejected_at) = self.rejected_at else { return Ok(()) };
        let history = SymbolTableHistory { environment: Environment::EmptyTable, interned: self.interned.clone() };
        let (texts, bytes, lengths) = history.flatten();
        let report = ffi::table_replay_with_rejected_string(rejected_at as u32, &bytes, &lengths);
        if report.rejections != 1 {
            return Err("OversizedStringIsRefused");
        }
        let (expected_ids, added) = history.oracle(&texts);
        check_report(&report, &texts, &expected_ids, &added)
    }
}

impl Explore for RejectionHistory {
    fn events(&self, out: &mut Vec<RejectionEvent>) {
        if self.interned.len() < 2 {
            out.extend([Text::Empty, Text::LetterNul].map(RejectionEvent::Intern));
        }
        if self.rejected_at.is_none() {
            out.push(RejectionEvent::InternOversized);
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

const THROWING_VALUE: u8 = 255;

//VC: ChunkedVector alone, with chunk shapes small enough to cross every boundary
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct VectorHistory {
    shape: u32,
    allow_throwing: bool,
    values: Vec<u8>,
}

impl VectorHistory {
    const SHAPES: [(usize, usize); 4] = [(1, 6), (2, 3), (3, 2), (4, 2)];

    fn capacity(&self) -> usize {
        let (chunk_size, chunk_count) = Self::SHAPES[self.shape as usize];
        chunk_size * chunk_count
    }
}

impl Machine for VectorHistory {
    type Event = u8;
    type Output = ();

    fn step(&mut self, value: u8, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.values.len() == self.capacity() {
            return Err(Disabled);
        }
        self.values.push(value);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let report = ffi::vector_replay(self.shape, &self.values);
        let kept: Vec<u64> = self.values.iter().filter(|value| **value != THROWING_VALUE).map(|value| *value as u64).collect();
        if report.unconstructed_visits != 0 {
            return Err("ForEachVisitsOnlyConstructedElements");
        }
        if report.bad_destructions != 0 || report.never_destroyed != 0 {
            return Err("EveryElementDestroyedExactlyOnce");
        }
        if report.read_back != kept {
            return Err("SubscriptReturnsAddedValue");
        }
        if report.visited != kept {
            return Err("ForEachVisitsInIndexOrder");
        }
        if !report.address_stable {
            return Err("ReferencesStayValid");
        }
        if report.size as usize != kept.len() || report.indices != (0..kept.len() as u32).collect::<Vec<_>>() {
            return Err("IndicesAreDense");
        }
        Ok(())
    }
}

impl Explore for VectorHistory {
    fn events(&self, out: &mut Vec<u8>) {
        if self.values.len() < self.capacity() {
            out.extend([1, 2]);
            if self.allow_throwing {
                out.push(THROWING_VALUE);
            }
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: print a verdict and return whether it passed
fn report_verdict<Success, Failure: std::fmt::Display>(
    name: &str, result: Result<Success, Failure>, describe: impl Fn(Success) -> String,
) -> bool {
    match result {
        Ok(success) => {
            println!("PASS {name}: {}", describe(success));
            true
        }
        Err(error) => {
            println!("FAIL {name}: {error}");
            false
        }
    }
}

fn check_table(environment: Environment) -> bool {
    let adds_past = move |state: &SymbolTableHistory, extra: usize| {
        let (texts, _, _) = state.flatten();
        state.oracle(&texts).1.len() > extra
    };
    let contains_after = |state: &SymbolTableHistory, text: Text, earlier: usize| {
        state.interned.iter().skip(earlier).any(|interned| *interned == text)
    };
    let started = std::time::Instant::now();
    let mut checker = klaw::checker(SymbolTableHistory { environment, interned: vec![] })
        .cover("same string twice (f2 visit path)", |state, _| state.interned.len() >= 2 && state.interned[0] == state.interned[1])
        .cover("two different strings with one 64-bit hash", |state, _| {
            state.interned.contains(&Text::CollisionLeft) && state.interned.contains(&Text::CollisionRight)
        })
        .cover("strings differing only after a NUL", |state, _| {
            state.interned.contains(&Text::LetterNulLetter) && state.interned.contains(&Text::LetterNulOtherLetter)
        })
        .cover("empty string (static sentinel path)", |state, _| state.interned.contains(&Text::Empty));
    match environment {
        Environment::ChunkBoundary => {
            checker = checker.cover("first element of the second chunk", move |state, _| adds_past(state, 1));
            checker = checker.cover("old symbol looked up after new chunk", move |state, _| {
                adds_past(state, 1) && contains_after(state, Text::FirstPrefilled, 2)
            });
        }
        Environment::HashGrowth => {
            checker = checker.cover("hash table grew", move |state, _| adds_past(state, 1));
            checker = checker.cover("NUL string from before the growth looked up after it", move |state, _| {
                adds_past(state, 1) && state.interned[0] == Text::LetterNul && contains_after(state, Text::LetterNul, 2)
            });
        }
        _ => {}
    }
    let result = checker.check();
    let elapsed = started.elapsed();
    report_verdict(&format!("SymbolTable in {environment:?}"), result, |covered| {
        format!("{:?} in {elapsed:.1?}", covered.stats)
    })
}

fn check_vector(shape: u32, allow_throwing: bool) -> bool {
    let state = VectorHistory { shape, allow_throwing, values: vec![] };
    let capacity = state.capacity();
    let result = klaw::checker(state)
        .cover("exactly one full chunk", move |state, _| state.values.len() == VectorHistory::SHAPES[shape as usize].0)
        .cover("vector at full capacity", move |state, _| state.values.len() == capacity)
        .check();
    let (chunk_size, chunk_count) = VectorHistory::SHAPES[shape as usize];
    let name = format!("ChunkedVector<{chunk_size}, {chunk_count}> throwing={allow_throwing}");
    report_verdict(&name, result, |covered| format!("{:?}", covered.stats))
}

fn main() {
    ffi::nix_init();
    let (left, right) = full_hash_collision();
    assert!(left != right && ffi::string_hash(&left) == ffi::string_hash(&right), "collision pair must collide");
    assert!(static_strings().iter().zip(EXPECTED_STATIC_PREFIX).all(|(found, expected)| found == expected));
    println!("static symbols {}, hash table grows after {}", static_strings().len(), ffi::hash_growth_threshold());

    let selected = std::env::args().nth(1).unwrap_or_default();
    let wants = |name: &str| selected.is_empty() || selected == name;
    let mut passed = true;
    if wants("vector") {
        for shape in 0..VectorHistory::SHAPES.len() as u32 {
            passed &= check_vector(shape, false);
        }
    }
    if wants("empty") {
        passed &= check_table(Environment::EmptyTable);
    }
    if wants("static") {
        passed &= check_table(Environment::StaticSymbols);
    }
    if wants("rejection") {
        let result = klaw::checker(RejectionHistory { interned: vec![], rejected_at: None })
            .cover("same string before and after the refusal", |state, _| {
                state.rejected_at == Some(1) && state.interned.len() == 2 && state.interned[0] == state.interned[1]
            })
            .check();
        passed &= report_verdict("SymbolTable refusing 4 GiB string", result, |covered| format!("{:?}", covered.stats));
    }
    if wants("chunk") {
        passed &= check_table(Environment::ChunkBoundary);
    }
    if wants("growth") {
        passed &= check_table(Environment::HashGrowth);
    }
    //VC: expected to fail: ChunkedVector gives no exception guarantee; kept separate from the verdict
    if wants("throwing") {
        check_vector(1, true);
    }
    std::process::exit(if passed { 0 } else { 1 });
}
