use klaw::{Disabled, History};

mod oracle;
use oracle::{Failure, Graph, Rules};

#[cxx::bridge]
pub mod ffi {
    //VC: kind: 1 register, 2 register two at once, 3 invalidate, 4 add signature, 5 delete files, 6 verify, 7 add realisation.
    //VC: references is a bitmask of the three paths; for 4 and 7 it is the number of the signature
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct Operation {
        kind: u8,
        path: u8,
        references: u8,
        other: u8,
        other_references: u8,
    }
    //VC: fault: 0 none, 1 busy, 2 disk full, 3 disk full and sqlite rolled back, 4 the intruder runs on the second connection.
    //VC: call is the number of the sqlite call at which the fault happens
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct Event {
        store: u8,
        operation: Operation,
        fault: u8,
        call: u8,
        intruder: Operation,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct View {
        valid: u8,
        references: [u8; 3],
        referrers: [u8; 3],
        content: [u8; 3],
        signatures: [u8; 3],
        realisation_rows: u8,
        realisation_outputs: u8,
        realisation_signatures: u8,
    }
    //VC: outcome: 0 done, 1 invalid path, 2 cycle, 3 in use, 4 sqlite error, 5 other error, 6 verify reported errors
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct Report {
        outcome: u8,
        intruder_outcome: u8,
        intruder_blocked: bool,
        reached: bool,
        calls: u8,
        busy_results: u8,
        files: u8,
        observed: bool,
        database: View,
        first: View,
        second: View,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init(with_realisations: bool);
        fn replay(events: &[Event], with_files: bool, with_second: bool, observe_between: bool, name_order: u8) -> Result<Vec<Report>>;
    }
}
use ffi::{Event, Operation, Report};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Graph,
    TwoStores,
    Faults,
    Intruder,
    Verify,
    Realisations,
}

impl Mode {
    //VC: opening a second store costs as much as the rest of a replay
    fn has_second_store(self) -> bool {
        matches!(self, Mode::TwoStores | Mode::Intruder | Mode::Realisations)
    }
}

struct Registration {
    part: (usize, usize),
    mode: Mode,
    rules: Rules,
    observe_between: bool,
    name_order: u8,
}

//VC: what one replay showed about its last event, next to the oracle's state
struct Seen {
    graph: Graph,
    last: Report,
    broken: Option<&'static str>,
    failures: usize,
    reregistered: bool,
    intruded: bool,
}

fn plain(operation: Operation) -> Event {
    Event { operation, ..Event::default() }
}

fn register(path: u8, references: u8) -> Operation {
    Operation { kind: 1, path, references, ..Operation::default() }
}

fn register_two(path: u8, references: u8, other: u8, other_references: u8) -> Operation {
    Operation { kind: 2, path, references, other, other_references }
}

fn single(kind: u8, path: u8, references: u8) -> Operation {
    Operation { kind, path, references, ..Operation::default() }
}

//VC: every register, batches where the first refers to the second, every invalidate, one signature for each valid path
fn graph_operations(graph: &Graph) -> Vec<Operation> {
    let mut out = Vec::new();
    for path in 0..3 {
        for references in 0..8 {
            out.push(register(path, references));
        }
        for other in (0..3).filter(|other| *other != path) {
            for other_references in [0, 1 << path, 1 << (3 - path - other)] {
                out.push(register_two(path, 1 << other, other, other_references));
            }
        }
        out.push(single(3, path, 0));
        if graph.is_valid(path) {
            out.push(single(4, path, 0));
        }
    }
    out
}

//VC: a smaller set for the searches that multiply it by fault positions
fn few_operations(graph: &Graph) -> Vec<Operation> {
    let mut out = vec![
        register(0, 0),
        register(1, 0b001),
        register(0, 0b010),
        register(2, 0b011),
        register(2, 0b100),
        register_two(0, 0b010, 1, 0b000),
        register_two(0, 0b010, 1, 0b001),
        register_two(1, 0b001, 2, 0b010),
    ];
    for path in 0..3 {
        out.push(single(3, path, 0));
        if graph.is_valid(path) {
            out.push(single(4, path, 1));
        }
    }
    out
}

fn setups() -> Vec<Operation> {
    vec![register(0, 0), register_two(0, 0, 1, 0b001), register_two(0, 0b001, 2, 0), register_two(1, 0, 2, 0b010)]
}

impl Registration {
    fn new(part: (usize, usize), mode: Mode, rules: Rules, observe_between: bool, name_order: u8) -> Self {
        Registration { part, mode, rules, observe_between, name_order }
    }

    //VC: compare one report with the oracle; returns the oracle's next state and the first broken rule
    fn judge(&self, before: &Graph, event: &Event, report: &Report) -> (Graph, Option<&'static str>) {
        let rules = &self.rules;
        let mut broken = None;
        let mut note = |rule: &'static str, bad: bool| {
            if bad && broken.is_none() && !rules.is_known(rule) {
                broken = Some(rule);
            }
        };
        let cycle_rule = if event.operation.is_cyclic_batch() { "NoCycles" } else { "NoCyclesWithOlderEdges" };
        let expected = before.apply(&event.operation, rules);
        let database = Graph::from_view(&report.database, report.files);
        let next;
        if event.fault == 2 || event.fault == 3 {
            note("InjectedErrorIsReported", report.outcome != 4);
            note("AllOrNothing", database != *before);
            next = before.clone();
        } else if event.fault == 4 {
            //VC: either order of the two whole operations is fine, with the outcomes of that order
            let orders = [(&event.operation, &event.intruder, true), (&event.intruder, &event.operation, false)];
            let mut matching = None;
            for (early, late, ours_first) in orders {
                let (middle, early_failure) = before.settle(early, rules);
                let (end, late_failure) = middle.settle(late, rules);
                let (ours, theirs) = if ours_first { (early_failure, late_failure) } else { (late_failure, early_failure) };
                if end == database && ours.matches(report.outcome) && theirs.matches(report.intruder_outcome) {
                    matching = Some(end);
                }
            }
            note("Serializable", matching.is_none());
            next = matching.unwrap_or_else(|| database.clone());
        } else {
            let after_retry = event.fault == 1;
            match expected {
                Ok(state) => {
                    note(if after_retry { "RetryHasNoSideEffects" } else { "AcceptsWhatIsAllowed" }, report.outcome != 0 && report.outcome != 6);
                    note(if after_retry { "RetryHasNoSideEffects" } else { "EffectIsExact" }, database != state);
                    note("VerifyReportsErrors", event.operation.kind == 6 && (report.outcome == 6) != state.has_missing_files());
                    next = if rules.is_known("EffectIsExact") { database.clone() } else { state };
                }
                Err(failure) => {
                    let rule = if failure == Failure::Cycle { cycle_rule } else { "RejectsWhatIsForbidden" };
                    note(rule, report.outcome == 0);
                    if report.outcome != 0 {
                        note("AllOrNothing", database != *before);
                        note("FailsForTheRightReason", !failure.matches(report.outcome));
                    }
                    next = if report.outcome == 0 { database.clone() } else { before.clone() };
                }
            }
        }
        note(cycle_rule, database.has_cycle() && !rules.is_known("NoCycles"));
        note("ReferencesAreValid", database.has_dangling_reference());
        if report.observed {
            note("SecondConnectionAgrees", !database.agrees_with(&report.second));
            note("ReferrersAreInverse", !Graph::from_view(&report.second, report.files).referrers_are_inverse(&report.second));
            note("ReferrersAreInverse", report.first.referrers != report.database.referrers);
            //VC: the first store may remember older answers only when the second one made the change
            if self.mode != Mode::TwoStores && event.fault != 4 {
                note("CacheKnowsValidity", report.first.valid != report.database.valid);
                note("CacheKnowsReferences", report.first.references != report.database.references);
                note("CacheKnowsContent", report.first.content != report.database.content);
                note("CacheKnowsSignatures", report.first.signatures != report.database.signatures);
            }
        }
        (next, broken)
    }
}

impl Registration {
    //VC: every event that may follow this history
    fn offer(&self, history: &[Event], seen: &Seen, out: &mut Vec<Event>) {
        let graph = &seen.graph;
        match self.mode {
            Mode::Graph => out.extend(graph_operations(graph).into_iter().map(plain)),
            Mode::TwoStores => {
                for store in 0..2 {
                    out.extend(few_operations(graph).into_iter().map(|operation| Event { store, operation, ..Event::default() }));
                }
            }
            Mode::Faults => match history.len() {
                0 => out.extend(setups().into_iter().map(plain)),
                1 => {
                    for operation in few_operations(graph) {
                        for fault in 1..=3 {
                            out.extend((0..26).map(|call| Event { operation, fault, call, ..Event::default() }));
                        }
                    }
                }
                _ => out.extend([register(0, 0), register(1, 0b001), register_two(0, 0b010, 1, 0), single(3, 0, 0), single(3, 1, 0)].map(plain)),
            },
            Mode::Intruder => match history.len() {
                0 => out.extend(setups().into_iter().map(plain)),
                _ => {
                    for operation in few_operations(graph) {
                        for intruder in few_operations(graph) {
                            //VC: the path vanishes before the signature is added: nix follows a null pointer and the process dies
                            let kills_nix = operation.kind == 4 && intruder.kind == 3 && operation.path == intruder.path;
                            if kills_nix && self.rules.is_known("SignatureOnVanishedPathIsAnError") {
                                continue;
                            }
                            out.extend((0..26).map(|call| Event { operation, fault: 4, call, intruder, ..Event::default() }));
                        }
                    }
                }
            },
            Mode::Verify => {
                if history.last().is_some_and(|event| event.operation.kind == 6) {
                    return;
                }
                //VC: build an acyclic graph in path order, then delete files in path order, then verify
                let deleting = history.iter().filter(|event| event.operation.kind == 5).map(|event| event.operation.path + 1).max();
                let built = history.iter().filter(|event| event.operation.kind == 1).count() as u8;
                if built < 3 && deleting.is_none() {
                    for references in 0..1 << (built + 1) {
                        out.push(plain(register(built, references)));
                    }
                }
                out.extend((deleting.unwrap_or(0)..built).map(|path| plain(single(5, path, 0))));
                if built > 0 {
                    out.push(plain(single(6, 0, 0)));
                }
            }
            Mode::Realisations => {
                let operations = [single(7, 0, 0), single(7, 0, 1), single(7, 1, 0)];
                for operation in operations {
                    out.push(plain(operation));
                    for intruder in operations {
                        out.extend((0..6).map(|call| Event { operation, fault: 4, call, intruder, ..Event::default() }));
                    }
                }
            }
        }
    }
}

impl History for &Registration {
    type Event = Event;
    type Observation = Seen;

    fn events(&self, history: &[Event], seen: &Seen, out: &mut Vec<Event>) {
        self.offer(history, seen, out);
        if history.len() == 1 {
            let mut position = 0;
            out.retain(|_| {
                position += 1;
                position % self.part.1 == self.part.0
            });
        }
    }

    fn replay(&self, history: &[Event]) -> Result<Seen, Disabled> {
        if std::env::var_os("PRINT_HISTORY").is_some() {
            eprintln!("{:?}", history.last());
        }
        let reports = ffi::replay(history, self.mode == Mode::Verify, self.mode.has_second_store(), self.observe_between, self.name_order)
            .unwrap_or_else(|error| panic!("nix threw outside an operation: {error} in {history:?}"));
        let mut seen = Seen { graph: Graph::default(), last: Report::default(), broken: None, failures: 0, reregistered: false, intruded: false };
        for (event, report) in history.iter().zip(&reports) {
            if event.fault != 0 && !report.reached || report.intruder_blocked {
                return Err(Disabled);
            }
            seen.reregistered |= event.operation.kind <= 2 && seen.graph.is_valid(event.operation.path);
            let (next, broken) = self.judge(&seen.graph, event, report);
            if let Some(rule) = broken {
                seen.broken.get_or_insert(rule);
            }
            seen.graph = next;
            seen.failures += (report.outcome != 0) as usize;
            seen.intruded |= event.fault == 4;
            seen.last = *report;
        }
        Ok(seen)
    }

    fn invariant(&self, seen: &Seen) -> Result<(), &'static str> {
        seen.broken.map_or(Ok(()), Err)
    }

    fn quiet(&self, _: &Seen) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: arguments: mode depth [known=rule,rule] [strict] [quietly] [order=0|1] [part=0/4]
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mode = match arguments[0].as_str() {
        "graph" => Mode::Graph,
        "two" => Mode::TwoStores,
        "faults" => Mode::Faults,
        "intruder" => Mode::Intruder,
        "verify" => Mode::Verify,
        "realisations" => Mode::Realisations,
        other => panic!("unknown mode {other}"),
    };
    let depth = arguments[1].parse().unwrap();
    let known = arguments.iter().find_map(|argument| argument.strip_prefix("known=")).unwrap_or("");
    let rules = Rules {
        known: known.split(',').map(String::from).collect(),
        with_files: mode == Mode::Verify,
        latest_references_win: arguments.iter().any(|argument| argument == "strict"),
    };
    let observe_between = !arguments.iter().any(|argument| argument == "quietly");
    let name_order = arguments.iter().any(|argument| argument == "order=1") as u8;
    //VC: part=1/4 keeps every fourth pair of first events, so that four processes share one search
    let part = arguments.iter().find_map(|argument| argument.strip_prefix("part=")).unwrap_or("0/1");
    let part = part.split_once('/').map(|(this, all)| (this.parse().unwrap(), all.parse().unwrap())).unwrap();
    ffi::nix_init(mode == Mode::Realisations);
    let model = Registration::new(part, mode, rules, observe_between, name_order);
    let started = std::time::Instant::now();
    let search = klaw::history(&model, depth);
    let result = match mode {
        Mode::Graph | Mode::TwoStores => search
            .cover("a path was registered again", |_, seen| seen.reregistered)
            .cover("rejected: unknown reference", |_, seen| seen.last.outcome == 1)
            .cover("rejected: cycle", |_, seen| seen.last.outcome == 2)
            .cover("rejected: in use", |_, seen| seen.last.outcome == 3)
            .cover("success after a failure", |_, seen| seen.failures > 0 && seen.last.outcome == 0 && seen.graph.edges() > 0)
            .cover("two edges", |_, seen| seen.graph.edges() >= 2)
            .check(),
        Mode::Faults => search
            .cover("a retry after busy", |_, seen| seen.last.busy_results == 0 && seen.last.reached && seen.last.outcome == 0)
            .cover("a disk error", |_, seen| seen.last.outcome == 4)
            .cover("success after a disk error", |_, seen| seen.failures > 0 && seen.last.outcome == 0 && seen.graph.edges() > 0)
            .check(),
        Mode::Intruder => search
            .cover("the second connection wrote in between", |_, seen| seen.intruded && seen.last.intruder_outcome == 0)
            .cover("a real busy result and retry", |_, seen| seen.last.busy_results > 0)
            .check(),
        Mode::Realisations => search
            .cover("the second connection wrote in between", |_, seen| seen.intruded && seen.last.intruder_outcome == 0)
            .cover("rejected: another output", |_, seen| seen.last.outcome == 5)
            .check(),
        Mode::Verify => search
            .cover("verify removed a path", |_, seen| seen.graph.valid_count() < 3 && seen.last.calls > 0)
            .cover("verify reported errors", |_, seen| seen.last.outcome == 6)
            .check(),
    };
    println!("{mode:?} depth {depth} took {:.1} s", started.elapsed().as_secs_f32());
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("{} {error}", if error.broken().is_none() && part.1 > 1 { "PART" } else { "FAIL" });
            if let Some(broken) = error.broken() {
                let reports = ffi::replay(&broken.events, mode == Mode::Verify, mode.has_second_store(), observe_between, name_order).unwrap();
                let last = reports.last().unwrap();
                println!("  outcome {} (second connection: {}), {} sqlite calls, files {:03b}", last.outcome, last.intruder_outcome, last.calls, last.files);
                for (name, view) in [("database", &last.database), ("first store", &last.first), ("second store", &last.second)] {
                    println!("  {name}: {view:?}");
                }
            }
            std::process::exit(1);
        }
    }
}
