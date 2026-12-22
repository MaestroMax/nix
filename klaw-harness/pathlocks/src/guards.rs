use crate::ffi::{self, GuardEvent};
use klaw::{Disabled, History};

//VC: guards 0 and 1 share a descriptor, as threads in LocalStore::addTempRoots do; guard 2 is the garbage collector
struct Guards {
    rule: &'static str,
}

struct Observed {
    //VC: per guard: does it exist, and does it hold the lock by the oracle
    exists: [bool; 3],
    holds: [bool; 3],
    view: ffi::GuardView,
}

const RULES: [&str; 3] =
    ["AcquiredGuardMeansTheLockIsHeld", "AcquiredIsSetWhenTheLockWasTaken", "NothingIsHeldWithoutAGuard"];

impl History for Guards {
    type Event = GuardEvent;
    type Observation = Observed;

    fn events(&self, _: &[GuardEvent], seen: &Observed, out: &mut Vec<GuardEvent>) {
        for guard in 0..3u8 {
            if seen.exists[guard as usize] {
                out.push(GuardEvent { guard, create: false, wait: false });
                continue;
            }
            out.push(GuardEvent { guard, create: true, wait: false });
            //VC: a waiting guard would block the process unless the lock is free for it
            let free = if guard == 2 {
                !seen.view.shared_held && !seen.view.exclusively_held
            } else {
                !seen.view.exclusively_held
            };
            if free {
                out.push(GuardEvent { guard, create: true, wait: true });
            }
        }
    }

    fn replay(&self, history: &[GuardEvent]) -> Result<Observed, Disabled> {
        let mut exists = [false; 3];
        let mut holds = [false; 3];
        for event in history {
            let guard = event.guard as usize;
            exists[guard] = event.create;
            holds[guard] = event.create && if guard == 2 { !holds[0] && !holds[1] } else { !holds[2] };
        }
        Ok(Observed { exists, holds, view: ffi::replay_guards(history) })
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        let view = &seen.view;
        let kept = match self.rule {
            "AcquiredGuardMeansTheLockIsHeld" => {
                (!(view.acquired[0] || view.acquired[1]) || view.shared_held)
                    && (!view.acquired[2] || view.exclusively_held)
            }
            "AcquiredIsSetWhenTheLockWasTaken" => (0..3).all(|guard| view.acquired[guard] || !seen.holds[guard]),
            _ => seen.exists.contains(&true) || !(view.shared_held || view.exclusively_held),
        };
        if kept { Ok(()) } else { Err(self.rule) }
    }
    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: each rule on its own, because the first broken one would hide the others
pub fn run() {
    for rule in RULES {
        match klaw::history(Guards { rule }, 5).check() {
            Ok(stats) => println!("PASS guards, rule {rule}: {stats:?}"),
            Err(error) => println!("FAIL guards: {error}"),
        }
    }
}
