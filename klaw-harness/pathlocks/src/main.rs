use klaw::{Disabled, Explore, Machine};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

mod guards;
mod slots;

#[cxx::bridge]
pub mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Phase {
        NotStarted,
        Locking,
        Refused,
        Holding,
        Releasing,
        Finished,
        Gone,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Operation {
        Nothing,
        Open,
        LockTrying,
        LockWaiting,
        Status,
        Unlink,
        Write,
        Close,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Fault {
        None,
        SignalWithoutInterrupt,
        SystemCallFails,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Action {
        Step,
        Interrupt,
        Signal,
        Fail,
        Kill,
    }
    //VC: paths is a bitmask of the two lockable paths
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    struct PartyProgram {
        paths: u8,
        wait: bool,
        delete_files: bool,
        unlock_explicitly: bool,
        lock_in_constructor: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct ScheduleEvent {
        party: u8,
        action: Action,
        operation: Operation,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct SystemCall {
        party: u8,
        operation: Operation,
        path: u8,
        result: i32,
        on_live_file: bool,
        foreign: bool,
        closed_descriptor: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct PartyView {
        phase: Phase,
        waiting: Operation,
        subject: i32,
        blocked: bool,
        interrupted: bool,
        threw: bool,
        unwinding: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct DescriptorView {
        party: u8,
        path: u8,
        inode: u64,
        open: bool,
        locked: bool,
        live: bool,
        marked: bool,
        awaited: bool,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct WorldView {
        last_event_enabled: bool,
        parties: Vec<PartyView>,
        descriptors: Vec<DescriptorView>,
        path_exists: Vec<bool>,
        path_marked: Vec<bool>,
        calls: Vec<SystemCall>,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum SlotAction {
        Construct,
        Lock,
        DeleteFiles,
        Unlock,
        MoveConstruct,
        MoveAssign,
        Destroy,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct SlotEvent {
        slot: u8,
        action: SlotAction,
        other: u8,
        paths: u8,
    }
    #[derive(Clone, Debug)]
    struct SlotView {
        last_lock_succeeded: bool,
        locked: Vec<bool>,
        extra_descriptors: i32,
        leaked_descriptors: i32,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct GuardEvent {
        guard: u8,
        create: bool,
        wait: bool,
    }
    #[derive(Clone, Debug)]
    struct GuardView {
        acquired: Vec<bool>,
        shared_held: bool,
        exclusively_held: bool,
    }

    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay_schedule(programs: &[PartyProgram], schedule: &[ScheduleEvent]) -> WorldView;
        fn replay_slots(events: &[SlotEvent]) -> SlotView;
        fn replay_guards(events: &[GuardEvent]) -> GuardView;
    }
}
use ffi::{Action, Operation, PartyProgram, PartyView, Phase, ScheduleEvent, WorldView};

pub const RULES: [&str; 7] = [
    "AtMostOneHolderPerPath",
    "HolderHasALockOnTheFileAtThePath",
    "RefusedAttemptReleasesEverything",
    "FinishedPartyKeepsNothing",
    "NobodyUnlinksALockFileAnotherPartyHolds",
    "DescriptorsAreNotUsedAfterClose",
    "AFileJudgedStaleIsNoLongerAtThePath",
];

#[derive(Debug)]
struct Setting {
    party_count: usize,
    programs: Vec<PartyProgram>,
    faults: Vec<(Action, Operation)>,
    fault_limit: u8,
    rules: Vec<&'static str>,
    accept_deadlock: bool,
    //VC: (index, count): only keep this part of the choices for the first party, so that searches can run side by side
    shard: (usize, usize),
}

//VC: what the rest of a run can depend on; inodes are renamed so that equal situations compare equal
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Situation {
    programs: Vec<PartyProgram>,
    parties: Vec<PartyView>,
    descriptors: Vec<ffi::DescriptorView>,
    path_exists: Vec<bool>,
    path_marked: Vec<bool>,
    faults_used: u8,
    broken: Option<&'static str>,
}

//VC: the C++ world cannot be cloned, so a state carries the schedule that rebuilds it; only the situation is compared
#[derive(Clone, Debug)]
struct Contest {
    setting: &'static Setting,
    schedule: Vec<ScheduleEvent>,
    situation: Situation,
    seen_stale: bool,
}

impl PartialEq for Contest {
    fn eq(&self, other: &Self) -> bool {
        self.situation == other.situation
    }
}
impl Eq for Contest {}
impl Hash for Contest {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.situation.hash(state);
    }
}

#[derive(Clone, Debug)]
enum Move {
    Choose(PartyProgram),
    Run(ScheduleEvent),
}

//VC: rename inodes per path: 0 is the file at the path now, others count from 1 in party order
fn rename_inodes(view: &mut WorldView) {
    view.descriptors.sort_by_key(|descriptor| (descriptor.party, descriptor.path));
    for path in 0..2 {
        let mut names: Vec<u64> = Vec::new();
        for descriptor in view.descriptors.iter_mut().filter(|descriptor| descriptor.path == path) {
            if !descriptor.open {
                descriptor.inode = u64::MAX;
            } else if descriptor.live {
                descriptor.inode = 0;
            } else {
                let position = names.iter().position(|name| *name == descriptor.inode).unwrap_or_else(|| {
                    names.push(descriptor.inode);
                    names.len() - 1
                });
                descriptor.inode = position as u64 + 1;
            }
        }
    }
}

impl Contest {
    fn new(setting: &'static Setting) -> Self {
        Contest {
            setting,
            schedule: vec![],
            situation: Situation {
                programs: vec![],
                parties: vec![],
                descriptors: vec![],
                path_exists: vec![],
                path_marked: vec![],
                faults_used: 0,
                broken: None,
            },
            seen_stale: false,
        }
    }

    //VC: the rules, from the comments in pathlocks.cc, gc.cc and local-store.cc
    fn broken_rule(&self, view: &WorldView) -> Option<&'static str> {
        let programs = &self.situation.programs;
        let holds = |party: usize, path: u8| {
            view.parties[party].phase == Phase::Holding && programs[party].paths & (1 << path) != 0
        };
        let has_descriptor = |party: usize| {
            view.descriptors.iter().any(|descriptor| descriptor.party as usize == party && descriptor.open)
        };
        let in_phase = |phase: Phase| (0..programs.len()).filter(move |party| view.parties[*party].phase == phase);
        let check = |rule: &'static str| -> bool {
            match rule {
                "AtMostOneHolderPerPath" => {
                    (0..2).all(|path| (0..programs.len()).filter(|party| holds(*party, path)).count() <= 1)
                }
                "HolderHasALockOnTheFileAtThePath" => (0..2).all(|path| {
                    (0..programs.len()).filter(|party| holds(*party, path)).all(|party| {
                        view.descriptors.iter().any(|descriptor| {
                            descriptor.party as usize == party
                                && descriptor.path == path
                                && descriptor.open
                                && descriptor.locked
                                && descriptor.live
                        })
                    })
                }),
                "RefusedAttemptReleasesEverything" => !in_phase(Phase::Refused).any(has_descriptor),
                "FinishedPartyKeepsNothing" => !in_phase(Phase::Finished).any(has_descriptor),
                "NobodyUnlinksALockFileAnotherPartyHolds" => !view.calls.iter().any(|call| call.foreign),
                "DescriptorsAreNotUsedAfterClose" => !view.calls.iter().any(|call| call.closed_descriptor),
                "AFileJudgedStaleIsNoLongerAtThePath" => !view
                    .calls
                    .iter()
                    .any(|call| call.operation == Operation::Status && call.result == 1 && call.on_live_file),
                _ => unreachable!(),
            }
        };
        self.setting.rules.iter().copied().find(|rule| !check(rule))
    }
}

impl Machine for Contest {
    type Event = Move;
    type Output = ffi::SystemCall;

    fn step(&mut self, event: Move, out: &mut Vec<ffi::SystemCall>) -> Result<(), Disabled> {
        match event {
            Move::Choose(program) => {
                self.situation.programs.push(program);
                if self.situation.programs.len() < self.setting.party_count {
                    return Ok(());
                }
            }
            Move::Run(event) => {
                self.schedule.push(event);
                self.situation.faults_used += (event.action != Action::Step) as u8;
            }
        }
        let mut view = ffi::replay_schedule(&self.situation.programs, &self.schedule);
        assert!(view.last_event_enabled || self.schedule.is_empty(), "offered a disabled event {:?}", self.schedule);
        out.extend(view.calls.iter().copied());
        self.seen_stale = view.calls.iter().any(|call| call.operation == Operation::Status && call.result == 1);
        self.situation.broken = self.broken_rule(&view);
        rename_inodes(&mut view);
        self.situation.parties = view.parties;
        self.situation.descriptors = view.descriptors;
        self.situation.path_exists = view.path_exists;
        self.situation.path_marked = view.path_marked;
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        self.situation.broken.map_or(Ok(()), Err)
    }
}

impl Explore for Contest {
    fn events(&self, out: &mut Vec<Move>) {
        let situation = &self.situation;
        if situation.programs.len() < self.setting.party_count {
            //VC: parties are interchangeable, so only offer programs in ascending order
            let least = situation.programs.last();
            let (shard, shard_count) = self.setting.shard;
            let offered = self.setting.programs.iter().enumerate().filter(|(index, program)| match least {
                None => index % shard_count == shard,
                Some(least) => least <= program,
            });
            out.extend(offered.map(|(_, program)| Move::Choose(*program)));
            return;
        }
        for (party, view) in situation.parties.iter().enumerate() {
            let mut offer = |action, operation| {
                out.push(Move::Run(ScheduleEvent { party: party as u8, action, operation }));
            };
            if view.phase == Phase::Gone {
                continue;
            }
            if !view.blocked {
                offer(Action::Step, Operation::Nothing);
            }
            if situation.faults_used == self.setting.fault_limit || view.phase == Phase::NotStarted {
                continue;
            }
            for (action, operation) in &self.setting.faults {
                let possible = match *action {
                    Action::Interrupt => !view.interrupted && view.phase != Phase::Finished,
                    Action::Signal => view.waiting == Operation::LockWaiting,
                    Action::Fail => view.waiting == *operation,
                    Action::Kill => true,
                    _ => false,
                };
                if possible {
                    offer(*action, *operation);
                }
            }
        }
    }

    fn quiet(&self) -> Result<(), &'static str> {
        let everybody_gone = self.situation.parties.iter().all(|party| party.phase == Phase::Gone);
        if everybody_gone || self.setting.accept_deadlock { Ok(()) } else { Err("Deadlock") }
    }
}

//VC: every combination of the options that callers use
fn all_programs(with_constructor: bool, with_explicit_unlock: bool) -> Vec<PartyProgram> {
    let mut programs = Vec::new();
    for paths in 1..=3 {
        for wait in [false, true] {
            for delete_files in [false, true] {
                for unlock_explicitly in [false, true] {
                    for lock_in_constructor in [false, true] {
                        if lock_in_constructor && !(wait && with_constructor) || unlock_explicitly && !with_explicit_unlock {
                            continue;
                        }
                        programs.push(PartyProgram { paths, wait, delete_files, unlock_explicitly, lock_in_constructor });
                    }
                }
            }
        }
    }
    programs.sort();
    programs
}

//VC: run one search and print one line; a counterexample is printed as the system calls it made
fn search(name: &str, setting: Setting, with_goals: bool) -> Option<&'static str> {
    let setting: &'static Setting = Box::leak(Box::new(setting));
    let start = Instant::now();
    let phase_count = |s: &Contest, phase: Phase| s.situation.parties.iter().filter(|p| p.phase == phase).count();
    let checker = klaw::checker(Contest::new(setting));
    let result = if with_goals {
        checker
            .cover("a waiting party is blocked", |s, _| s.situation.parties.iter().any(|p| p.blocked))
            .cover("an attempt was refused", move |s, _| phase_count(s, Phase::Refused) > 0)
            .cover("a stale file was detected", |s, _| s.seen_stale)
            .cover("two holders of different paths", move |s, _| phase_count(s, Phase::Holding) == 2)
            .cover("holder of both paths", move |s, _| {
                s.situation.parties.iter().zip(&s.situation.programs).any(|(p, q)| p.phase == Phase::Holding && q.paths == 3)
            })
            .check()
            .map(|covered| covered.stats)
            .map_err(|error| (error.rule(), error.to_string(), error.into_violation()))
    } else {
        checker.check().map_err(|error| (error.rule(), error.to_string(), error.into_violation()))
    };
    let seconds = start.elapsed().as_secs_f32();
    match result {
        Ok(stats) => {
            println!("PASS {name}: {stats:?} in {seconds:.1} s");
            None
        }
        Err((rule, message, violation)) => {
            println!("FAIL {name}: {} in {seconds:.1} s", rule.unwrap_or(&message));
            if let Some(violation) = violation {
                explain(&violation);
            }
            rule
        }
    }
}

//VC: print a counterexample step by step
fn explain(violation: &klaw::Violation<Contest>) {
    for step in violation.replay().steps() {
        match &step.event {
            Move::Choose(program) => println!("      choose {program:?}"),
            Move::Run(event) => {
                let calls: Vec<String> = step
                    .outputs
                    .iter()
                    .map(|c| format!("{:?}(p{}) = {}{}", c.operation, c.path, c.result, if c.foreign { " FOREIGN" } else { "" }))
                    .collect();
                let phase = step.state.situation.parties[event.party as usize].phase;
                println!("      party {} {:?}: {} -> {phase:?}", event.party, event.action, calls.join(", "));
            }
        }
    }
}

//VC: checks the state comparison itself: random runs that meet in equal situations must agree on what every event does next
fn check_comparison(setting: Setting, seed: u64, seconds: u64, length_limit: usize) {
    let setting: &'static Setting = Box::leak(Box::new(setting));
    let mut random = seed;
    let mut pick = |count: usize| {
        random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((random >> 33) as usize) % count
    };
    let mut known: HashMap<(Situation, String), (Situation, Contest)> = HashMap::new();
    let (mut steps, mut meetings) = (0, 0);
    let start = Instant::now();
    while start.elapsed().as_secs() < seconds {
        let mut contest = Contest::new(setting);
        loop {
            let mut events = Vec::new();
            contest.events(&mut events);
            if events.is_empty() {
                break;
            }
            let event = events.swap_remove(pick(events.len()));
            let key = (contest.situation.clone(), format!("{event:?}"));
            contest.step(event, &mut vec![]).unwrap();
            contest.situation.broken = None;
            steps += 1;
            match known.get(&key) {
                Some((expected, earlier)) => {
                    meetings += 1;
                    if *expected != contest.situation {
                        println!("FAIL comparison: equal situations differ after {:?}", key.1);
                        for run in [earlier, &contest] {
                            println!("  programs {:?}", run.situation.programs);
                            for length in 1..=run.schedule.len() {
                                let view = ffi::replay_schedule(&run.situation.programs, &run.schedule[..length]);
                                let event = run.schedule[length - 1];
                                println!("    party {} {:?} {:?}: {:?}", event.party, event.action, event.operation, view.calls);
                            }
                        }
                        return;
                    }
                }
                None => drop(known.insert(key, (contest.situation.clone(), contest.clone()))),
            }
            //VC: a party can spin forever on a file that could not be unlinked
            if contest.schedule.len() > length_limit {
                break;
            }
        }
    }
    println!("PASS comparison, {} parties: {steps} steps, {meetings} repeated situation and event pairs agree", setting.party_count);
}

fn main() {
    ffi::nix_init();
    let argument = |position: usize| std::env::args().nth(position).and_then(|text| text.parse::<usize>().ok());
    let mode = std::env::args().nth(1).unwrap_or("all".into());
    let party_count = argument(2).unwrap_or(2);
    let shard = (argument(3).unwrap_or(0), argument(4).unwrap_or(1));
    if mode == "all" || mode == "faultless" {
        search(
            &format!("no faults, {party_count} parties, shard {shard:?}"),
            Setting {
                party_count,
                programs: all_programs(false, party_count < 3),
                faults: vec![],
                fault_limit: 0,
                rules: RULES.to_vec(),
                accept_deadlock: false,
                shard,
            },
            shard.1 == 1,
        );
    }
    if mode == "all" || mode == "faults" {
        let faults = [
            ("interrupt", Action::Interrupt, Operation::Nothing),
            ("signal without interrupt", Action::Signal, Operation::Nothing),
            ("open fails", Action::Fail, Operation::Open),
            ("write fails", Action::Fail, Operation::Write),
            ("unlink fails", Action::Fail, Operation::Unlink),
            ("process killed", Action::Kill, Operation::Nothing),
        ];
        //VC: here a shard is a share of the faults; after a rule breaks, search again without it until the rest passes
        for (name, action, operation) in faults.into_iter().skip(shard.0).step_by(shard.1) {
            let mut rules = RULES.to_vec();
            let mut accept_deadlock = false;
            loop {
                let broken = search(
                    &format!("one fault ({name}), {party_count} parties, {} rules, deadlock {accept_deadlock}", rules.len()),
                    Setting {
                        party_count,
                        programs: all_programs(true, true),
                        faults: vec![(action, operation)],
                        fault_limit: 1,
                        rules: rules.clone(),
                        accept_deadlock,
                        shard: (0, 1),
                    },
                    false,
                );
                match broken {
                    None => break,
                    Some("Deadlock") => accept_deadlock = true,
                    Some(rule) => rules.retain(|kept| *kept != rule),
                }
            }
        }
    }
    if mode == "comparison" {
        let failures = [Operation::Open, Operation::Write, Operation::Unlink].map(|operation| (Action::Fail, operation));
        let mut faults = vec![(Action::Interrupt, Operation::Nothing), (Action::Signal, Operation::Nothing), (Action::Kill, Operation::Nothing)];
        faults.extend(failures);
        let mut programs = all_programs(true, true);
        if party_count > 2 {
            programs.retain(|program| program.paths != 2 && program.delete_files);
        }
        let setting = Setting { party_count, programs, faults, fault_limit: 1, rules: vec![], accept_deadlock: true, shard: (0, 1) };
        check_comparison(setting, shard.0 as u64 + 1, 30, argument(5).unwrap_or(80));
    }
    //VC: one fault kind, a few programs over one path, and the rules named in RULES; arguments: party count, fault, shard, shard count
    if mode == "single" {
        let (action, operation) = [
            (Action::Interrupt, Operation::Nothing),
            (Action::Signal, Operation::Nothing),
            (Action::Fail, Operation::Open),
            (Action::Fail, Operation::Write),
            (Action::Fail, Operation::Unlink),
            (Action::Kill, Operation::Nothing),
        ][shard.0];
        let wanted = std::env::var("RULES").unwrap_or(RULES.join(","));
        let mut programs = all_programs(true, true);
        if party_count > 2 {
            programs.retain(|program| program.paths == 1 && !program.unlock_explicitly && !program.lock_in_constructor);
        }
        search(
            &format!("one fault ({action:?} {operation:?}), {party_count} parties, rules {wanted}"),
            Setting {
                party_count,
                programs,
                faults: vec![(action, operation)],
                fault_limit: 1,
                rules: RULES.into_iter().filter(|rule| wanted.contains(rule)).collect(),
                accept_deadlock: false,
                shard: (argument(4).unwrap_or(0), argument(5).unwrap_or(1)),
            },
            false,
        );
    }
    if mode == "all" || mode == "slots" {
        slots::run(if mode == "slots" { party_count } else { 5 });
    }
    if mode == "all" || mode == "guards" {
        guards::run();
    }
}
