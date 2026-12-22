use klaw::{Disabled, History};

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Step {
        action: u8,
        kind: u8,
        count: u32,
    }
    #[derive(Clone, Copy, Debug)]
    struct Block {
        address: u64,
        size: u32,
        kind: u8,
        allocated_at: u8,
        dropped_at: u8,
        zeroed: bool,
        intact: bool,
    }
    struct Replay {
        blocks: Vec<Block>,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay_allocations(steps: &[Step]) -> Replay;
    }
}
use ffi::{Block, Step};

const ALLOCATE: u8 = 0;
const DROP: u8 = 1;
const COLLECT: u8 = 2;
const KINDS: u8 = 6;
//VC: more blocks than one 4 KiB refill holds, so the free list runs empty at least once
const MANY: u32 = 300;

//VC: one evaluator memory; allocate objects of six kinds, drop them, and collect, in every order
struct Allocator;

struct Observed {
    violation: Option<&'static str>,
    collections_after_drop: usize,
    reused: bool,
}

//VC: a live block never shares a byte with another block that is live at the same time
fn overlaps(blocks: &[Block]) -> (bool, bool) {
    let mut sorted: Vec<&Block> = blocks.iter().collect();
    sorted.sort_by_key(|block| block.address);
    let (mut overlap, mut reused) = (false, false);
    for (index, first) in sorted.iter().enumerate() {
        for second in &sorted[index + 1..] {
            if second.address >= first.address + first.size as u64 {
                break;
            }
            let (early, late) = if first.allocated_at <= second.allocated_at { (first, second) } else { (second, first) };
            let early_was_gone = early.dropped_at != 0 && early.dropped_at < late.allocated_at;
            overlap |= !early_was_gone;
            reused |= early_was_gone;
        }
    }
    (overlap, reused)
}

impl History for Allocator {
    type Event = Step;
    type Observation = Observed;

    fn events(&self, history: &[Step], _: &Observed, out: &mut Vec<Step>) {
        for kind in 0..KINDS {
            for count in [1, MANY] {
                out.push(Step { action: ALLOCATE, kind, count });
            }
            let live = history.iter().rev().take_while(|step| !(step.action == DROP && step.kind == kind))
                .any(|step| step.action == ALLOCATE && step.kind == kind);
            if live {
                out.push(Step { action: DROP, kind, count: 0 });
            }
        }
        if history.last().is_some_and(|step| step.action != COLLECT) {
            out.push(Step { action: COLLECT, kind: 0, count: 0 });
        }
    }

    fn replay(&self, history: &[Step]) -> Result<Observed, Disabled> {
        let blocks = ffi::replay_allocations(history).blocks;
        let (overlap, reused) = overlaps(&blocks);
        let expected: u32 = history.iter().filter(|step| step.action == ALLOCATE).map(|step| step.count).sum();
        let violation = if blocks.len() != expected as usize {
            Some("EveryRequestIsServed")
        } else if blocks.iter().any(|block| !block.zeroed) {
            Some("NewMemoryIsZeroed")
        } else if overlap {
            Some("LiveBlocksDoNotOverlap")
        } else if blocks.iter().any(|block| !block.intact) {
            Some("LiveBlocksKeepTheirContents")
        } else if blocks.iter().any(|block| block.address % 16 != 0) {
            Some("BlocksAreAligned")
        } else {
            None
        };
        let first_drop = history.iter().position(|step| step.action == DROP).unwrap_or(history.len());
        let collections_after_drop = history[first_drop..].iter().filter(|step| step.action == COLLECT).count();
        Ok(Observed { violation, collections_after_drop, reused })
    }

    fn invariant(&self, seen: &Observed) -> Result<(), &'static str> {
        seen.violation.map_or(Ok(()), Err)
    }
    fn quiet(&self, _: &Observed) -> Result<(), &'static str> {
        Ok(())
    }
}

fn main() {
    ffi::nix_init();
    let depth = std::env::args().nth(1).map_or(4, |text| text.parse().unwrap());
    let result = klaw::history(Allocator, depth)
        .cover("a collection after a drop", |_, seen| seen.collections_after_drop > 0)
        .cover("a dropped block was handed out again", |_, seen| seen.reused)
        .check();
    match result {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
