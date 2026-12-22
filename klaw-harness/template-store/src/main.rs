use klaw::{Disabled, History};

#[cxx::bridge]
mod ffi {
    //VC: paths is a bitmask of the two lockable paths; 0 means unlock
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct LockEvent {
        party: u8,
        paths: u8,
        delete_files: bool,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay_locks(events: &[LockEvent]) -> Result<Vec<u8>>;
        fn store_smoke() -> Result<bool>;
    }
}
use ffi::LockEvent;

//VC: Two parties try to lock subsets of two paths without waiting, and unlock with or without deleting the lock files.
struct TwoParties;

//VC: held[party] is the oracle's view of what each party holds
struct Observed {
    held: [u8; 2],
    wrong: bool,
    refused_attempts: usize,
}

impl History for TwoParties {
    type Event = LockEvent;
    type Observation = Observed;

    fn events(&self, _: &[LockEvent], seen: &Observed, out: &mut Vec<LockEvent>) {
        for party in 0..2u8 {
            if seen.held[party as usize] != 0 {
                out.push(LockEvent { party, paths: 0, delete_files: false });
                continue;
            }
            for paths in 1..=3 {
                for delete_files in [false, true] {
                    out.push(LockEvent { party, paths, delete_files });
                }
            }
        }
    }

    fn replay(&self, history: &[LockEvent]) -> Result<Observed, Disabled> {
        let results = ffi::replay_locks(history).expect("nix threw");
        let mut seen = Observed { held: [0, 0], wrong: false, refused_attempts: 0 };
        for (event, result) in history.iter().zip(results) {
            let party = event.party as usize;
            if event.paths == 0 {
                seen.held[party] = 0;
                continue;
            }
            //VC: rule: an attempt succeeds exactly when the other party holds none of the wanted paths
            let should_succeed = seen.held[1 - party] & event.paths == 0;
            seen.wrong |= (result == 1) != should_succeed;
            seen.refused_attempts += (result == 0) as usize;
            seen.held[party] = if result == 1 { event.paths } else { 0 };
        }
        Ok(seen)
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        if seen.wrong { Err("LockSucceedsExactlyWhenFree") } else { Ok(()) }
    }
    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    ffi::nix_init();
    println!("local store smoke test: {:?}", ffi::store_smoke().map_err(|e| e.to_string()));
    let result = klaw::history(TwoParties, 4)
        .cover("an attempt was refused", |_, seen| seen.refused_attempts > 0)
        .check();
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
