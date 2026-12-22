use klaw::{Disabled, History};

#[cxx::bridge]
mod ffi {
    //VC: register or delete `path`; a registration can bring a companion without references in the same transaction
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Event {
        party: u8,
        remove: bool,
        path: u8,
        references: u8,
        companion: u8,
    }
    //VC: sets of paths are bitmasks
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct Snapshot {
        succeeded: bool,
        valid: u8,
        references: [u8; 3],
        dangling: bool,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay(events: &[Event]) -> Result<Vec<Snapshot>>;
    }
}
use ffi::{Event, Snapshot};

const NOBODY: u8 = 3;

//VC: the documented rules for one event: registration needs valid references, deletion needs no other referrers,
//VC: and an event that fails changes nothing
fn step(before: Snapshot, event: Event) -> Snapshot {
    let mut after = Snapshot { succeeded: false, dangling: false, ..before };
    let path = event.path as usize;
    if event.remove {
        let in_use = (0..3).any(|other| other != path && before.references[other] & (1 << path) != 0);
        if in_use {
            return after;
        }
        after.valid &= !(1 << path);
        after.references[path] = 0;
    } else {
        let companion = if event.companion == NOBODY { 0 } else { 1 << event.companion };
        let valid = before.valid | 1 << path | companion;
        if event.references & !valid != 0 {
            return after;
        }
        after.valid = valid;
        after.references[path] |= event.references;
    }
    after.succeeded = true;
    after
}

//VC: `prefix` runs before every history, so that a longer history fits in the same search
struct TwoProcesses {
    prefix: Vec<Event>,
}

struct Observed {
    now: Snapshot,
    wrong: bool,
    failed_registrations: usize,
    registered_again: bool,
    stale_then_missing: bool,
    stale_then_new: bool,
    rolled_back_then_referenced: bool,
}

impl History for TwoProcesses {
    type Event = Event;
    type Observation = Observed;

    fn events(&self, _: &[Event], seen: &Observed, out: &mut Vec<Event>) {
        for path in 0..3u8 {
            let others = [(path + 1) % 3, (path + 2) % 3];
            let is_valid = seen.now.valid & (1 << path) != 0;
            let plain = Event { party: 0, remove: false, path, references: 0, companion: NOBODY };
            for party in 0..2 {
                if is_valid {
                    out.push(Event { party, remove: true, ..plain });
                } else {
                    out.push(Event { party, ..plain });
                }
            }
            for other in others {
                out.push(Event { references: 1 << other, ..plain });
            }
            //VC: rolls back after its first insert whenever the referenced path is not valid
            for (reference, companion) in [(others[0], others[1]), (others[1], others[0])] {
                out.push(Event { references: 1 << reference, companion, ..plain });
            }
        }
    }

    fn replay(&self, history: &[Event]) -> Result<Observed, Disabled> {
        let events: Vec<Event> = self.prefix.iter().chain(history).copied().collect();
        let snapshots = ffi::replay(&events).expect("nix threw");
        let mut seen = Observed {
            now: Snapshot::default(),
            wrong: false,
            failed_registrations: 0,
            registered_again: false,
            stale_then_missing: false,
            stale_then_new: false,
            rolled_back_then_referenced: false,
        };
        //VC: paths that party 0 registered or referenced and party 1 deleted afterwards, and whether they came back
        let (mut known, mut stale, mut renewed) = (0u8, 0u8, 0u8);
        //VC: paths whose insert party 0 rolled back, and whether another path was registered since and got that id
        let (mut rolled_back, mut id_reused) = (0u8, false);
        for (event, snapshot) in events.iter().zip(snapshots) {
            let expected = step(seen.now, *event);
            seen.wrong |= snapshot != expected;
            let bit = 1 << event.path;
            seen.failed_registrations += (!event.remove && !expected.succeeded) as usize;
            if !event.remove && event.party == 0 {
                seen.stale_then_missing |= event.references & stale & !renewed != 0;
                seen.stale_then_new |= event.references & stale & renewed != 0;
            }
            if !event.remove {
                seen.rolled_back_then_referenced |= event.party == 0 && id_reused && event.references & rolled_back != 0;
                if expected.succeeded {
                    id_reused |= rolled_back != 0 && seen.now.valid & bit == 0;
                    rolled_back &= !bit;
                } else {
                    rolled_back |= !seen.now.valid & (bit | if event.companion == NOBODY { 0 } else { 1 << event.companion });
                }
            }
            if expected.succeeded && event.remove {
                if event.party == 1 { stale |= known & bit } else { known &= !bit; stale &= !bit }
                renewed &= !bit;
            } else if expected.succeeded {
                seen.registered_again |= stale & bit != 0;
                renewed |= stale & bit;
                if event.party == 0 { known |= bit }
            }
            seen.now = expected;
        }
        Ok(seen)
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        if seen.wrong { Err("DatabaseMatchesTheDocumentedRules") } else { Ok(()) }
    }
    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    ffi::nix_init();
    let mut arguments = std::env::args().skip(1).map(|text| text.parse::<usize>().expect("a number"));
    let (depth, prefix_length) = (arguments.next().unwrap_or(4), arguments.next().unwrap_or(0));
    //VC: a history can only start with a registration, and by renaming it registers path 0
    let first = Event { party: 0, remove: false, path: 0, references: 0, companion: NOBODY };
    let second = Event { party: 1, remove: true, ..first };
    let model = TwoProcesses { prefix: [first, second][..prefix_length].to_vec() };
    let result = klaw::history(model, depth)
        .cover("a registration rolled back", |_, seen| seen.failed_registrations > 0)
        .cover("a reference to a path the other process deleted", |_, seen| seen.stale_then_missing)
        .cover("a reference to a rolled back path after another path took its id", |_, seen| seen.rolled_back_then_referenced)
        //VC: this one needs four events, so without a prefix it is not required
        .cover("a reference to a path deleted and registered again", |model, seen| model.prefix.is_empty() || seen.stale_then_new)
        .check();
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
