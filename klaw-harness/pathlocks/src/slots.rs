use crate::ffi::{self, SlotAction, SlotEvent};
use klaw::{Disabled, History};

//VC: three PathLocks variables in one party: which paths does each own, by the documented meaning of a move
struct Slots {
    allow_assignment_over_held_locks: bool,
}

struct Observed {
    owned: [Option<u8>; 3],
    broken: Option<&'static str>,
    moved_while_held: bool,
    assigned_to_self: bool,
}

impl History for Slots {
    type Event = SlotEvent;
    type Observation = Observed;

    fn events(&self, _: &[SlotEvent], seen: &Observed, out: &mut Vec<SlotEvent>) {
        for slot in 0..3u8 {
            let mut offer = |action, other, paths| out.push(SlotEvent { slot, action, other, paths });
            match seen.owned[slot as usize] {
                None => {
                    offer(SlotAction::Construct, 0, 0);
                    for other in (0..3).filter(|other| seen.owned[*other as usize].is_some()) {
                        offer(SlotAction::MoveConstruct, other, 0);
                    }
                }
                Some(owned) => {
                    if owned == 0 {
                        (1..=3).for_each(|paths| offer(SlotAction::Lock, 0, paths));
                    }
                    for other in (0..3).filter(|other| seen.owned[*other as usize].is_some()) {
                        if owned == 0 || other == slot || self.allow_assignment_over_held_locks {
                            offer(SlotAction::MoveAssign, other, 0);
                        }
                    }
                    offer(SlotAction::DeleteFiles, 0, 0);
                    offer(SlotAction::Unlock, 0, 0);
                    offer(SlotAction::Destroy, 0, 0);
                }
            }
        }
    }

    fn replay(&self, history: &[SlotEvent]) -> Result<Observed, Disabled> {
        let mut seen = Observed { owned: [None; 3], broken: None, moved_while_held: false, assigned_to_self: false };
        let mut expected_lock = false;
        for event in history {
            let slot = event.slot as usize;
            let other = event.other as usize;
            match event.action {
                SlotAction::Construct => seen.owned[slot] = Some(0),
                SlotAction::Lock => {
                    let taken = seen.owned.iter().flatten().fold(0, |all, owned| all | owned);
                    expected_lock = taken & event.paths == 0;
                    seen.owned[slot] = Some(if expected_lock { event.paths } else { 0 });
                }
                SlotAction::Unlock => seen.owned[slot] = Some(0),
                SlotAction::MoveConstruct | SlotAction::MoveAssign => {
                    let moved = seen.owned[other].replace(0);
                    seen.moved_while_held |= moved != Some(0) && slot != other;
                    seen.assigned_to_self |= slot == other && moved != Some(0);
                    seen.owned[slot] = moved;
                }
                SlotAction::Destroy => seen.owned[slot] = None,
                _ => {}
            }
        }
        let view = ffi::replay_slots(history);
        let owned = seen.owned.iter().flatten().fold(0u8, |all, owned| all | owned);
        if history.last().is_some_and(|event| event.action == SlotAction::Lock)
            && view.last_lock_succeeded != expected_lock
        {
            seen.broken = Some("LockSucceedsExactlyWhenNoVariableOwnsThePath");
        } else if (0..2).any(|path| view.locked[path] != (owned & (1 << path) != 0)) {
            seen.broken = Some("KernelLockExistsExactlyWhileAVariableOwnsIt");
        } else if view.extra_descriptors != owned.count_ones() as i32 || view.leaked_descriptors != 0 {
            seen.broken = Some("OneDescriptorPerOwnedPath");
        }
        Ok(seen)
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        seen.broken.map_or(Ok(()), Err)
    }
    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: once with assignment over a variable that holds locks, once without it
pub fn run(depth: usize) {
    for allow_assignment_over_held_locks in [true, false] {
        let result = klaw::history(Slots { allow_assignment_over_held_locks }, depth)
            .cover("a held lock was moved", |_, seen| seen.moved_while_held)
            .cover("a held lock was assigned to itself", |_, seen| seen.assigned_to_self)
            .check();
        let name = format!("slots, assignment over held locks: {allow_assignment_over_held_locks}");
        match result {
            Ok(covered) => println!("PASS {name}, depth {depth}: {:?}", covered.stats),
            Err(error) => println!("FAIL {name}: {error}"),
        }
    }
}
