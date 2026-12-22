use klaw::{Disabled, History};
use std::cell::Cell;

#[cxx::bridge]
mod ffi {
    //VC: kind: 0 act, 1 remove the user's link, 2 exit, 3 crash, 4 collect
    //VC: party: 0 and 1 are long-lived processes, 2 is a new process that exits after the event
    //VC: action: 0 add path, 1 add temporary root, 2 add permanent root, 3 query path info, 4 add path and permanent root
    //VC: stage: when the action happens inside a collection; 0 never, 1 before roots are read, 2 at a stale link,
    //VC: 3 at a stale temporary roots file, 4 before deletion starts, 5 at the first deletion, 6 at the second
    #[derive(Clone, Copy, PartialEq, Eq, Default)]
    struct StoreEvent {
        kind: u8,
        party: u8,
        action: u8,
        path: u8,
        stage: u8,
        action_party: u8,
        limited: bool,
        interrupt_after: u32,
    }
    #[derive(Clone, Debug, Default)]
    struct StepResult {
        valid: u8,
        on_disk: u8,
        damaged: u8,
        dangling: bool,
        unknown_entries: u32,
        deleted: u8,
        deleted_before_action: u8,
        action_ran: bool,
        action_failed: bool,
        interrupted: bool,
        failed: bool,
        reported_bug: bool,
        acknowledged_early: bool,
        message: String,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay_store(seed: u8, shared_process: bool, events: &[StoreEvent]) -> Result<Vec<StepResult>>;
        fn interruption_points(seed: u8) -> Result<u32>;
    }
}
use ffi::{StepResult, StoreEvent};

const ADD: u8 = 0;
const TEMPORARY: u8 = 1;
const PERMANENT: u8 = 2;
const QUERY: u8 = 3;
const ADD_PERMANENT: u8 = 4;
const SHORT_LIVED: u8 = 2;

impl std::fmt::Debug for StoreEvent {
    //VC: print an event as a sentence, so that a counterexample can be read directly
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let party = |number: u8| ["A", "B", "NewProcess"][number as usize];
        let action = ["add", "add_temporary_root", "add_permanent_root", "query_path_info", "add_and_root_permanently"][self.action as usize];
        let path = ["leaf", "middle", "top"][self.path as usize];
        match self.kind {
            0 => write!(out, "{}.{action}({path})", party(self.party)),
            1 => write!(out, "remove_user_link({path})"),
            2 => write!(out, "{}.exit", party(self.party)),
            3 => write!(out, "{}.crash", party(self.party)),
            _ => {
                write!(out, "{}.collect", party(self.party))?;
                if self.limited {
                    write!(out, "[limited]")?;
                }
                if self.interrupt_after > 0 {
                    write!(out, "[interrupted at check {}]", self.interrupt_after)?;
                }
                let stage = ["", "before roots are read", "at the stale link", "at the stale temporary roots file", "before deletion", "at deletion 1", "at deletion 2"];
                if self.stage > 0 {
                    write!(out, "[{}: {}.{action}({path})]", stage[self.stage as usize], party(self.action_party))?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alphabet {
    Sequential,
    Concurrent,
    Interrupted,
}

struct Processes {
    alphabet: Alphabet,
    seed: u8,
    shared_process: bool,
    paths: u8,
    with_query: bool,
    only_new_process_collects: bool,
    stages: Vec<u8>,
    collectors: Vec<u8>,
    check_bug_message: bool,
    interruption_points: u32,
    replays: Cell<usize>,
}

//VC: what the documented rules say about the store, independent of the C++ code
#[derive(Clone, Default)]
struct Oracle {
    valid: u8,
    leftover: u8,
    temporary: [u8; 3],
    permanent: u8,
    opened: [bool; 2],
    queried: [u8; 2],
}

#[derive(Default)]
struct Observed {
    oracle: Oracle,
    broken: Option<&'static str>,
    detail: String,
    last: StepResult,
    kept_by_root_during_collection: bool,
    waited_for_deletion: bool,
    deleted_something: bool,
}

//VC: a path refers to the one before it, so its closure is itself and every lower path
fn closure(mask: u8) -> u8 {
    if mask == 0 { 0 } else { (1u8 << (8 - mask.leading_zeros())).wrapping_sub(1) }
}

impl Oracle {
    //VC: the store right after the seed was prepared
    fn new(seed: u8) -> Oracle {
        let valid = match seed {
            0 => 0,
            1 => 0b001,
            _ => 0b111,
        };
        Oracle { valid, ..Oracle::default() }
    }

    fn live(&self) -> u8 {
        closure((self.permanent | self.temporary[0] | self.temporary[1] | self.temporary[2]) & self.valid)
    }

    //VC: apply an action; None when the caller would break the contract (a reference that is missing)
    fn act(&mut self, party: u8, action: u8, path: u8) -> Option<()> {
        let bit = 1u8 << path;
        let adds = action == ADD || action == ADD_PERMANENT;
        if adds && path > 0 && self.valid & (bit >> 1) == 0 {
            return None;
        }
        if action == PERMANENT && self.valid & bit == 0 {
            return None;
        }
        if action == QUERY {
            self.queried[party as usize] |= bit;
            return Some(());
        }
        self.temporary[party as usize] |= bit;
        if adds {
            self.valid |= bit;
            self.leftover &= !bit;
        }
        if action == PERMANENT || action == ADD_PERMANENT {
            self.permanent |= bit;
        }
        Some(())
    }

    //VC: advance by one event and compare with the real store; Ok(Some(rule)) names the broken rule
    fn step(&mut self, event: &StoreEvent, real: &StepResult) -> Result<Option<&'static str>, Disabled> {
        if event.party < 2 {
            self.opened[event.party as usize] = true;
        }
        let mut exact = true;
        match event.kind {
            0 => self.act(event.party, event.action, event.path).ok_or(Disabled)?,
            1 => self.permanent &= !(1 << event.path),
            2 | 3 => {
                self.temporary[event.party as usize] = 0;
                self.opened[event.party as usize] = false;
                self.queried[event.party as usize] = 0;
            }
            _ => {
                let live = self.live();
                if real.deleted & live != 0 {
                    return Ok(Some("RootedPathDeleted"));
                }
                if event.stage > 0 {
                    if !real.action_ran {
                        return Err(Disabled);
                    }
                    self.opened[(event.action_party as usize).min(1)] = true;
                    //VC: paths deleted before the action are gone; everything else must survive if the action roots it
                    self.valid &= !real.deleted_before_action;
                    let being_deleted = real.deleted_before_action & (1 << event.path) != 0;
                    if being_deleted && event.action == ADD && event.path > 0 && self.live() & (1 << (event.path - 1)) == 0 {
                        return Err(Disabled);
                    }
                    self.act(event.action_party, event.action, event.path).ok_or(Disabled)?;
                }
                let live = self.live();
                if live & !real.valid != 0 {
                    return Ok(Some("RootedPathInvalidated"));
                }
                if live & !real.on_disk != 0 {
                    return Ok(Some("RootedPathMissingOnDisk"));
                }
                if event.limited || event.interrupt_after > 0 {
                    exact = false;
                    if real.valid & !self.valid != 0 {
                        return Ok(Some("PathAppeared"));
                    }
                    if event.limited && self.valid & !live != 0 && real.deleted == 0 {
                        return Ok(Some("LimitedCollectionMadeNoProgress"));
                    }
                    self.leftover |= if event.interrupt_after > 0 { self.valid & !real.valid & real.on_disk } else { 0 };
                    self.valid = real.valid;
                } else {
                    self.valid = live;
                    self.leftover &= self.temporary[0] | self.temporary[1] | self.temporary[2];
                }
            }
        }
        if real.failed || real.action_failed {
            return Ok(Some("UnexpectedError"));
        }
        if real.acknowledged_early {
            return Ok(Some("AcknowledgedDuringDeletion"));
        }
        if real.dangling || closure(real.valid) != real.valid {
            return Ok(Some("ReferrerValidWithoutReference"));
        }
        if real.valid & !real.on_disk != 0 {
            return Ok(Some("ValidPathMissingOnDisk"));
        }
        if real.damaged & real.valid != 0 {
            return Ok(Some("ValidPathDamaged"));
        }
        if self.valid & !real.valid != 0 {
            return Ok(Some("AddedPathIsNotValid"));
        }
        if exact && (real.valid & !self.valid != 0 || real.on_disk & !(self.valid | self.leftover) != 0) {
            return Ok(Some("GarbageKept"));
        }
        if event.kind == 4 && event.interrupt_after == 0 && !event.limited && real.unknown_entries > 0 {
            return Ok(Some("UnknownEntriesKept"));
        }
        Ok(None)
    }
}

impl History for Processes {
    type Event = StoreEvent;
    type Observation = Observed;

    //VC: offer only events that can change something; parties are interchangeable, so B may act only after A has
    fn events(&self, history: &[StoreEvent], seen: &Observed, out: &mut Vec<StoreEvent>) {
        let oracle = &seen.oracle;
        let after_collection = history.last().is_some_and(|event| event.kind == 4 && event.interrupt_after == 0 && !event.limited);
        let party_is_offered = |party: u8| party == 0 || history.iter().any(|event| event.party == 0 || (event.stage > 0 && event.action_party == 0));
        let base = StoreEvent::default();
        for party in (0..2u8).filter(|&party| party_is_offered(party)) {
            let open = oracle.opened[party as usize];
            for path in 0..self.paths {
                let bit = 1 << path;
                let rooted = oracle.temporary[party as usize] & bit != 0;
                if !(rooted && oracle.valid & bit != 0) {
                    out.push(StoreEvent { party, action: ADD, path, ..base });
                }
                if !rooted {
                    out.push(StoreEvent { party, action: TEMPORARY, path, ..base });
                }
                if self.with_query && oracle.queried[party as usize] & bit == 0 {
                    out.push(StoreEvent { party, action: QUERY, path, ..base });
                }
            }
            if open && !self.shared_process {
                out.push(StoreEvent { kind: 2, party, ..base });
                if oracle.temporary[party as usize] != 0 {
                    out.push(StoreEvent { kind: 3, party, ..base });
                }
            }
            if !after_collection && open && !self.only_new_process_collects {
                out.push(StoreEvent { kind: 4, party, ..base });
            }
        }
        for path in 0..self.paths {
            let bit = 1 << path;
            if oracle.permanent & bit == 0 {
                out.push(StoreEvent { party: SHORT_LIVED, action: ADD_PERMANENT, path, ..base });
            } else {
                out.push(StoreEvent { kind: 1, party: SHORT_LIVED, path, ..base });
            }
        }
        if !after_collection {
            out.push(StoreEvent { kind: 4, party: SHORT_LIVED, ..base });
            out.push(StoreEvent { kind: 4, party: SHORT_LIVED, limited: true, ..base });
        }
        if self.alphabet == Alphabet::Concurrent {
            for &stage in &self.stages {
                for &party in &self.collectors {
                    for action_party in 0..2u8 {
                        for action in [ADD, TEMPORARY, PERMANENT] {
                            for path in 0..self.paths {
                                if oracle.temporary[action_party as usize] & (1 << path) == 0 {
                                    out.push(StoreEvent { kind: 4, party, action, path, stage, action_party, ..base });
                                }
                            }
                        }
                    }
                }
            }
        }
        if self.alphabet == Alphabet::Interrupted && !history.iter().any(|event| event.interrupt_after > 0) {
            for interrupt_after in 1..=self.interruption_points {
                out.push(StoreEvent { kind: 4, party: SHORT_LIVED, interrupt_after, ..base });
            }
        }
    }

    fn replay(&self, history: &[StoreEvent]) -> Result<Observed, Disabled> {
        self.replays.set(self.replays.get() + 1);
        if std::env::var_os("SHOW").is_some() {
            eprintln!("{history:?}");
        }
        let results = ffi::replay_store(self.seed, self.shared_process, history).expect("nix threw");
        let mut seen = Observed { oracle: Oracle::new(self.seed), ..Observed::default() };
        for (event, real) in history.iter().zip(results) {
            let before = seen.oracle.valid;
            let rule = seen.oracle.step(event, &real)?;
            //VC: a short-lived process loses its temporary roots at the end of the event
            seen.oracle.temporary[2] = 0;
            if seen.broken.is_none() {
                seen.broken = rule;
                if rule.is_none() && self.check_bug_message && real.reported_bug {
                    seen.broken = Some("CollectorReportedInternalBug");
                }
            }
            if event.kind == 4 {
                seen.deleted_something |= real.deleted != 0;
                let bit = 1 << event.path;
                seen.kept_by_root_during_collection |= event.stage >= 4 && before & bit != 0 && real.valid & bit != 0 && real.deleted_before_action & bit == 0 && real.deleted != 0;
                seen.waited_for_deletion |= event.stage >= 5 && real.deleted_before_action & bit != 0;
            }
            seen.detail = format!("{real:?}");
            seen.last = real;
        }
        Ok(seen)
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        match seen.broken {
            Some(rule) => {
                println!("  observation: {}", seen.detail);
                Err(rule)
            }
            None => Ok(()),
        }
    }

    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: arguments: alphabet seed depth paths [query] [new-process-collects] [in-process] [shared] [bug-message] [stages=1,4,5,6]
//VC: in-process: the collector is long-lived process A, as in automatic garbage collection, instead of a new process
fn main() {
    ffi::nix_init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let number = |index: usize| arguments[index].parse::<u8>().unwrap();
    let alphabet = match arguments[0].as_str() {
        "sequential" => Alphabet::Sequential,
        "concurrent" => Alphabet::Concurrent,
        "interrupted" => Alphabet::Interrupted,
        other => panic!("unknown alphabet {other}"),
    };
    let stages = arguments
        .iter()
        .find_map(|argument| argument.strip_prefix("stages="))
        .unwrap_or("1,4,5,6")
        .split(',')
        .map(|stage| stage.parse().unwrap())
        .collect();
    let model = Processes {
        alphabet,
        seed: number(1),
        shared_process: has("shared"),
        paths: number(3),
        with_query: has("query"),
        only_new_process_collects: has("new-process-collects"),
        stages,
        collectors: if has("in-process") { vec![0] } else { vec![SHORT_LIVED] },
        check_bug_message: has("bug-message"),
        interruption_points: ffi::interruption_points(number(1)).unwrap() + 1,
        replays: Cell::new(0),
    };
    println!("{arguments:?}: {} interruption points", model.interruption_points);
    let started = std::time::Instant::now();
    let during_deletion = model.stages.iter().all(|&stage| stage >= 5);
    let histories = klaw::history(model, number(2) as usize);
    let summary = match alphabet {
        Alphabet::Concurrent => {
            let histories = histories.cover("something was deleted", |_, seen| seen.deleted_something);
            let histories = if during_deletion {
                histories
                    .cover("a path was kept because of a root added during the collection", |_, seen| seen.kept_by_root_during_collection)
                    .cover("a client waited for the deletion of its path", |_, seen| seen.waited_for_deletion)
            } else {
                histories
            };
            histories.check()
        }
        Alphabet::Interrupted => histories
            .cover("interrupted after a deletion", |_, seen| seen.last.interrupted && seen.last.deleted != 0)
            .cover("interrupted with an invalid path left on disk", |_, seen| seen.last.interrupted && seen.oracle.leftover != 0)
            .check(),
        Alphabet::Sequential => histories.cover("something was deleted", |_, seen| seen.deleted_something).check(),
    };
    let seconds = started.elapsed().as_secs_f64();
    match summary {
        Ok(covered) => println!("PASS in {seconds:.1} s {:?}\n{covered:?}", covered.stats),
        Err(error) => {
            println!("FAIL in {seconds:.1} s {error}");
            std::process::exit(1);
        }
    }
}
