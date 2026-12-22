use klaw::{Disabled, History};

#[cxx::bridge]
mod ffi {
    //VC: masks have one bit per object of the graph; chosen is the set given to `nix store delete`
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    struct Scenario {
        graph: u8,
        valid: u16,
        roots: u16,
        reversed: bool,
        keep_outputs: bool,
        keep_derivations: bool,
        specific: bool,
        chosen: u16,
        must_delete: bool,
        delete_referrers: bool,
        ignore_liveness: bool,
    }
    #[derive(Clone, Copy, Debug, Default)]
    struct Outcome {
        valid: u16,
        on_disk: u16,
        reported_dead: u16,
        failed: bool,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init(derivation_root: &str);
        fn collect_once(scenario: &Scenario) -> Result<Outcome>;
    }
}
use ffi::{Outcome, Scenario};

//VC: references of each object, (derivation, outputs) pairs, and (output, recorded deriver) pairs
struct Graph {
    references: &'static [u16],
    outputs: &'static [(u16, u16)],
    derivers: &'static [(u16, u16)],
}

const GRAPHS: [Graph; 3] = [
    //VC: 0 source, 1 one.drv, 2 one, 3 two.drv, 4 two, 5 fixedA.drv, 6 fixedB.drv, 7 fixed (built by fixedA.drv)
    Graph {
        references: &[0, 1 << 0, 1 << 0, 1 << 0 | 1 << 1, 1 << 2, 0, 0, 0],
        outputs: &[(1, 2), (3, 4), (5, 7), (6, 7)],
        derivers: &[(2, 1), (4, 3), (7, 5)],
    },
    //VC: 0 leaf, 1 left, 2 right, 3 top
    Graph { references: &[0, 1, 1, 0b110], outputs: &[], derivers: &[] },
    //VC: 0 floating.drv, 1 its output, known only through a realisation
    Graph { references: &[0, 0], outputs: &[(0, 1)], derivers: &[(1, 0)] },
];

//VC: add everything reachable from `from` through references and the two keep settings, among valid paths
fn reachable(scenario: &Scenario, from: u16) -> u16 {
    let graph = &GRAPHS[scenario.graph as usize];
    let mut seen = from & scenario.valid;
    loop {
        let mut next = seen;
        for (index, references) in graph.references.iter().enumerate() {
            if seen & (1 << index) != 0 {
                next |= references;
            }
        }
        if !scenario.specific {
            for &(derivation, output) in graph.outputs {
                if scenario.keep_outputs && seen & (1 << derivation) != 0 {
                    next |= 1 << output;
                }
            }
            for &(output, deriver) in graph.derivers {
                if scenario.keep_derivations && seen & (1 << output) != 0 {
                    next |= 1 << deriver;
                }
            }
        }
        next &= scenario.valid;
        if next == seen {
            return seen;
        }
        seen = next;
    }
}

//VC: valid paths that refer to `object`, directly or not, including itself
fn referrers(scenario: &Scenario, object: usize) -> u16 {
    let count = GRAPHS[scenario.graph as usize].references.len();
    (0..count).filter(|&other| reachable(&Scenario { keep_outputs: false, keep_derivations: false, ..*scenario }, 1 << other) & (1 << object) != 0).fold(0, |mask, other| mask | 1 << other)
}

struct Policy {
    part: usize,
    parts: usize,
    graph: u8,
    specific: bool,
}

impl Policy {
    //VC: every closed set of valid paths, every subset of it as roots, and every combination of options
    fn scenarios(&self) -> Vec<Scenario> {
        let references = GRAPHS[self.graph as usize].references;
        let all = 1u16 << references.len();
        let mut out = Vec::new();
        for valid in 0..all {
            let closed = references.iter().enumerate().all(|(index, wanted)| valid & (1 << index) == 0 || wanted & !valid == 0);
            if !closed {
                continue;
            }
            for roots in (0..all).filter(|roots| roots & !valid == 0) {
                for options in 0..8u8 {
                    let base = Scenario { graph: self.graph, valid, roots, specific: self.specific, ..Scenario::default() };
                    let bit = |index: u8| options & (1 << index) != 0;
                    if self.specific {
                        for chosen in 1..all {
                            if bit(2) && !bit(0) {
                                continue;
                            }
                            out.push(Scenario { must_delete: bit(0), delete_referrers: bit(1), ignore_liveness: bit(2), chosen, reversed: chosen & 1 != 0, ..base });
                        }
                    } else {
                        out.push(Scenario { reversed: bit(0), keep_outputs: bit(1), keep_derivations: bit(2), ..base });
                    }
                }
            }
        }
        out.into_iter().enumerate().filter(|(index, _)| index % self.parts == self.part).map(|(_, scenario)| scenario).collect()
    }
}

struct Seen {
    scenario: Option<Scenario>,
    outcome: Outcome,
}

impl History for Policy {
    type Event = Scenario;
    type Observation = Seen;

    fn events(&self, _: &[Scenario], _: &Seen, out: &mut Vec<Scenario>) {
        out.extend(self.scenarios());
    }

    fn replay(&self, history: &[Scenario]) -> Result<Seen, Disabled> {
        match history {
            [] => Ok(Seen { scenario: None, outcome: Outcome::default() }),
            [scenario, ..] => Ok(Seen { scenario: Some(*scenario), outcome: ffi::collect_once(scenario).expect("nix threw") }),
        }
    }

    fn invariant(&self, seen: &Seen) -> Result<(), &'static str> {
        let Some(scenario) = seen.scenario else { return Ok(()) };
        let live = if scenario.ignore_liveness { 0 } else { reachable(&scenario, scenario.roots) };
        let real = seen.outcome;
        let fail = |rule: &'static str| {
            println!("  {rule} live {live:b} observation: {real:?} {scenario:?}");
            //VC: REPORT_ALL lists every failing scenario instead of stopping at the first
            if std::env::var_os("REPORT_ALL").is_some() { Ok(()) } else { Err(rule) }
        };
        if live & !real.valid != 0 {
            return fail("LivePathDeleted");
        }
        if real.valid != real.on_disk {
            return fail("DatabaseDiskMismatch");
        }
        if !scenario.specific {
            if real.failed {
                return fail("UnexpectedError");
            }
            if real.valid != live {
                return fail("GarbageKept");
            }
            if real.reported_dead != scenario.valid & !live {
                return fail("ReportedDeadDiffersFromDeleted");
            }
            return Ok(());
        }
        let mut deletable = 0;
        let mut refused = false;
        for object in (0..16).filter(|object| scenario.chosen & (1 << object) != 0) {
            let users = referrers(&scenario, object);
            if users & live == 0 && (scenario.delete_referrers || users & !scenario.chosen == 0) {
                deletable |= users;
            } else {
                refused = true;
            }
        }
        let deleted = scenario.valid & !real.valid;
        if deleted & !deletable != 0 {
            return fail("DeletedMoreThanAsked");
        }
        if real.failed != (scenario.must_delete && refused) {
            return fail("ErrorExactlyWhenRefused");
        }
        if !real.failed && deleted != deletable {
            return fail("DeletedLessThanAsked");
        }
        Ok(())
    }

    fn quiet(&self, _: &Seen) -> Result<(), &'static str> {
        Ok(())
    }
}

//VC: arguments: DERIVATION_ROOT build|floating|specific PART PARTS
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    ffi::nix_init(&arguments[0]);
    let (graph, specific) = match arguments[1].as_str() {
        "build" => (0, false),
        "floating" => (2, false),
        "specific" => (1, true),
        other => panic!("unknown graph {other}"),
    };
    let model = Policy { part: arguments[2].parse().unwrap(), parts: arguments[3].parse().unwrap(), graph, specific };
    println!("{:?}: {} scenarios", &arguments[1..], model.scenarios().len());
    let started = std::time::Instant::now();
    let result = klaw::history(model, 1)
        .cover("something deleted and something kept", |_, seen| {
            seen.scenario.is_some_and(|scenario| seen.outcome.valid != scenario.valid && seen.outcome.valid != 0)
        })
        .check();
    let seconds = started.elapsed().as_secs_f64();
    match result {
        Ok(covered) => println!("PASS in {seconds:.1} s {:?}", covered.stats),
        Err(error) => {
            println!("FAIL in {seconds:.1} s {error}");
            std::process::exit(1);
        }
    }
}
