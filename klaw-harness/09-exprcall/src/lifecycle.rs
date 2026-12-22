//VC: Model "lifecycle": a fixed graph of thunks and delayed applications over one flaky operation. Every history of
//VC: forces, each with its own outcome for the flaky operation, is replayed on fresh values.
//VC: Rules, from eval-error.hh and value.hh: a success and an ordinary failure are remembered; a RecoverableEvalError
//VC: "should be retried instead of rethrown"; an interruption is retried; a StackOverflowError "should not be cached".
use crate::{count_evaluation, ffi};
use klaw::{Disabled, History};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    Origin,
    PlusOne,
    AppliedLambda,
    AppliedPrimitive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeds,
    Throws,
    Interrupted,
    Recoverable,
    ExceedsDepth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Force(Node, Outcome);

pub struct Lifecycle {
    pub depth_failure_is_retried: bool,
}

pub struct Seen {
    expected: String,
    actual: String,
    retried: [bool; 4],
    remembered_failure: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Settled {
    No,
    Value(i64),
    Failure,
    DepthFailure,
}

const NODES: [Node; 4] = [Node::Origin, Node::PlusOne, Node::AppliedLambda, Node::AppliedPrimitive];
const OUTCOMES: [Outcome; 5] =
    [Outcome::Succeeds, Outcome::Throws, Outcome::Interrupted, Outcome::Recoverable, Outcome::ExceedsDepth];

struct Specification {
    settled: [Settled; 4],
    depth_failure_is_retried: bool,
}

impl Specification {
    //VC: force one node; returns the visible result and whether the flaky operation ran
    fn force(&mut self, node: usize, outcome: Outcome) -> (Settled, String, bool) {
        let (settled, text, ran) = match self.settled[node] {
            Settled::Value(number) => return (Settled::Value(number), format!("int {number}"), false),
            Settled::Failure => return (Settled::Failure, "throw flaky".into(), false),
            Settled::DepthFailure => return (Settled::DepthFailure, "overflow".into(), false),
            Settled::No if node == 0 || node == 3 => {
                let (settled, text) = match outcome {
                    Outcome::Succeeds => (Settled::Value(10), "int 10"),
                    Outcome::Throws => (Settled::Failure, "throw flaky"),
                    Outcome::Interrupted => (Settled::No, "interrupted"),
                    Outcome::Recoverable => (Settled::No, "recoverable"),
                    Outcome::ExceedsDepth if self.depth_failure_is_retried => (Settled::No, "overflow"),
                    Outcome::ExceedsDepth => (Settled::DepthFailure, "overflow"),
                };
                (settled, text.to_string(), true)
            }
            Settled::No => match self.force(0, outcome) {
                (Settled::Value(number), _, ran) => {
                    let sum = number + node as i64;
                    (Settled::Value(sum), format!("int {sum}"), ran)
                }
                other => other,
            },
        };
        self.settled[node] = settled;
        (settled, text, ran)
    }
}

impl History for Lifecycle {
    type Event = Force;
    type Observation = Seen;

    fn events(&self, _: &[Force], _: &Seen, out: &mut Vec<Force>) {
        out.extend(NODES.iter().flat_map(|node| OUTCOMES.iter().map(|outcome| Force(*node, *outcome))));
    }

    fn replay(&self, history: &[Force]) -> Result<Seen, Disabled> {
        let mut specification =
            Specification { settled: [Settled::No; 4], depth_failure_is_retried: self.depth_failure_is_retried };
        let mut expected = String::new();
        let mut steps = Vec::new();
        let mut ran_before = [false; 4];
        let mut retried = [false; 4];
        let mut remembered_failure = false;
        for Force(node, outcome) in history {
            let index = *node as usize;
            let was = specification.settled[index];
            let (_, text, ran) = specification.force(index, *outcome);
            remembered_failure |= was == Settled::Failure;
            retried[index] |= ran && ran_before[index];
            ran_before[index] |= ran;
            let label = if !ran { "" } else if *node == Node::AppliedPrimitive { "1" } else { "0" };
            expected += &format!("{text}:{label};");
            steps.extend([index as u8, *outcome as u8]);
        }
        count_evaluation();
        Ok(Seen { expected, actual: ffi::force_graph(&steps), retried, remembered_failure })
    }

    fn invariant(&self, seen: &Seen) -> Result<(), &'static str> {
        if seen.expected == seen.actual { Ok(()) } else { Err("FailuresAreRememberedOrRetriedAsDocumented") }
    }
}

pub fn check() -> bool {
    let mut passed = true;
    if std::env::var("AUDIT").is_ok() {
        let stats = klaw::history(Lifecycle { depth_failure_is_retried: false }, 3).audit().check();
        println!("lifecycle audit, depth 3: {:?}", stats.map_err(|error| error.to_string()));
    }
    for (name, depth_failure_is_retried) in [("depth failure remembered (what nix does)", false), ("depth failure retried (eval-error.hh)", true)] {
        let start = std::time::Instant::now();
        let result = klaw::history(Lifecycle { depth_failure_is_retried }, 4)
            .cover("thunk retried after a transient failure", |_, seen| seen.retried[1])
            .cover("delayed application of a lambda retried", |_, seen| seen.retried[2])
            .cover("delayed application of a primitive retried", |_, seen| seen.retried[3])
            .cover("remembered failure forced again", |_, seen| seen.remembered_failure)
            .check();
        match result {
            Ok(covered) => println!("lifecycle/{name}: PASS, {:?}, {:?}", covered.stats, start.elapsed()),
            Err(error) => {
                //VC: the retried variant is expected to fail; it documents finding 1
                passed &= depth_failure_is_retried;
                println!("lifecycle/{name}: FAIL {error}");
                if let Some(broken) = error.broken() {
                    let seen = Lifecycle { depth_failure_is_retried }.replay(&broken.events).unwrap();
                    println!("  expected {}\n  actual   {}", seen.expected, seen.actual);
                }
            }
        }
    }
    passed
}
