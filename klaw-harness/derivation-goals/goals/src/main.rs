use klaw::{Disabled, History};
use std::collections::{BTreeMap, BTreeSet};

#[cxx::bridge]
mod ffi {
    //VC: one output (0 = out, 1 = dev) of an earlier node
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Need {
        node: u8,
        output: u8,
    }
    //VC: kind: 0 input-addressed, 1 fixed, 2 floating, 3 impure, 4 dynamic input-addressed, 5 dynamic floating
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Node {
        kind: u8,
        outputs: u8,
        needs: Vec<Need>,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Configuration {
        separate_evaluation_store: bool,
        reverse_names: bool,
        keep_going: bool,
        content_addressed_feature: bool,
        failing_node: u8,
    }
    //VC: outputs is a bitmask, 0 asks for all outputs
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Want {
        node: u8,
        outputs: u8,
    }
    //VC: action: 0 build, 1 check, 2 repair, 3 delete outputs, 4 corrupt outputs
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Step {
        action: u8,
        wants: Vec<Want>,
    }
    #[derive(Clone, Debug)]
    struct NamedContent {
        output: u8,
        content: String,
    }
    #[derive(Clone, Debug)]
    struct WantResult {
        want: u8,
        success: bool,
        status: u8,
        outputs: Vec<NamedContent>,
        message: String,
    }
    #[derive(Clone, Debug)]
    struct Located {
        node: u8,
        output: u8,
        content: String,
    }
    #[derive(Clone, Debug)]
    struct Outcome {
        thrown: String,
        results: Vec<WantResult>,
        built: Vec<String>,
        valid_contents: Vec<String>,
        located: Vec<Located>,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn replay(graph: &[Node], configuration: &Configuration, steps: &[Step]) -> Result<Vec<Outcome>>;
    }
}
use ffi::{Configuration, Need, Node, Step, Want};

const INPUT_ADDRESSED: u8 = 0;
const FIXED: u8 = 1;
const FLOATING: u8 = 2;
const IMPURE: u8 = 3;
const DYNAMIC_INPUT_ADDRESSED: u8 = 4;
const DYNAMIC_FLOATING: u8 = 5;
const NOBODY: u8 = 255;
const OUTPUT_NAMES: [&str; 2] = ["out", "dev"];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Graph {
    nodes: Vec<Node>,
    configuration: Configuration,
}

//VC: the first event picks the graph, every later event is a step on its store
#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Choose(Graph),
    Do(Step),
}

impl Graph {
    //VC: same names as the shim
    fn name(&self, node: usize) -> String {
        let letter = if self.configuration.reverse_names { b'z' - node as u8 } else { b'a' + node as u8 };
        (letter as char).to_string()
    }
    fn is_dynamic(&self, node: usize) -> bool {
        self.nodes[node].kind >= DYNAMIC_INPUT_ADDRESSED
    }
    //VC: manual: output paths are known in advance for fixed outputs, and for input-addressed derivations whose inputs all have known paths
    fn paths_known_in_advance(&self, node: usize) -> bool {
        match self.nodes[node].kind {
            FIXED => true,
            INPUT_ADDRESSED | DYNAMIC_INPUT_ADDRESSED => self.nodes[node].needs.iter().all(|need| {
                !self.is_dynamic(need.node as usize) && self.paths_known_in_advance(need.node as usize)
            }),
            _ => false,
        }
    }
    fn all_outputs(&self, node: usize) -> u8 {
        if self.nodes[node].kind == FIXED { 1 } else { (1 << self.nodes[node].outputs) - 1 }
    }
}

//VC: the oracle's store: the current content of each valid output, and every valid content
#[derive(Clone, Default)]
struct World {
    outputs: BTreeMap<(usize, u8), String>,
    producers: BTreeSet<usize>,
    valid_contents: BTreeSet<String>,
    times_built: BTreeMap<usize, usize>,
}

//VC: one call to the goal machinery; every derivation is built at most once per run
struct Run<'a> {
    graph: &'a Graph,
    world: &'a mut World,
    built: Vec<String>,
    impure_outputs: BTreeMap<(usize, u8), String>,
    status_built: BTreeSet<usize>,
}

impl Run<'_> {
    fn is_valid(&self, node: usize, outputs: u8) -> bool {
        (0..2u8).filter(|output| outputs & (1 << output) != 0).all(|output| self.content(node, output).is_some())
    }
    fn content(&self, node: usize, output: u8) -> Option<&String> {
        let source = if self.graph.nodes[node].kind == IMPURE { &self.impure_outputs } else { &self.world.outputs };
        source.get(&(node, output))
    }
    //VC: make the wanted outputs valid; false if something needed fails
    fn realise(&mut self, node: usize, outputs: u8) -> bool {
        let graph = self.graph;
        let description = &graph.nodes[node];
        if graph.is_dynamic(node) && self.world.producers.insert(node) {
            self.built.push(format!("{}-producer", graph.name(node)));
        }
        let lookup_before_inputs = graph.paths_known_in_advance(node) || description.needs.is_empty();
        if lookup_before_inputs && self.is_valid(node, outputs) {
            return true;
        }
        let mut inputs_succeeded = true;
        for need in &description.needs {
            inputs_succeeded &= self.realise(need.node as usize, 1 << need.output);
        }
        if !inputs_succeeded {
            return false;
        }
        if self.is_valid(node, outputs) {
            return true;
        }
        self.built.push(graph.name(node));
        self.status_built.insert(node);
        let earlier_builds = self.world.times_built.entry(node).or_insert(0);
        let mark = if description.kind == IMPURE { format!("#{earlier_builds}") } else { String::new() };
        *earlier_builds += 1;
        if graph.configuration.failing_node == node as u8 {
            return false;
        }
        let mut value = String::new();
        for need in &description.needs {
            value += self.content(need.node as usize, need.output).unwrap();
            value.push(',');
        }
        for output in 0..2u8 {
            if graph.all_outputs(node) & (1 << output) == 0 {
                continue;
            }
            let label = format!("{}.{}", graph.name(node), OUTPUT_NAMES[output as usize]);
            let content = if description.kind == FIXED { label } else { format!("{label}{mark}({value})") };
            self.world.valid_contents.insert(content.clone());
            if description.kind == IMPURE {
                self.impure_outputs.insert((node, output), content);
            } else {
                self.world.outputs.insert((node, output), content);
            }
        }
        true
    }
}

#[derive(Default)]
struct Observed {
    graph: Option<Graph>,
    steps: usize,
    world: World,
    broken: Option<&'static str>,
    cut_off: bool,
    partly_valid_request: bool,
    impure_rebuilt: bool,
    producer_ran: bool,
    failure_reported: bool,
    shared_request: bool,
    late_validity: bool,
}

//VC: which steps the search may take
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Normal,
    Failing,
    Check,
    Repair,
}

struct Model {
    graphs: Vec<Graph>,
    scope: Scope,
    total_steps: usize,
    verbose: bool,
}

impl Model {
    //VC: compare one build step with the oracle and return the first rule it breaks
    fn judge(&self, graph: &Graph, step: &Step, outcome: &ffi::Outcome, seen: &mut Observed) -> Option<&'static str> {
        let before = seen.world.clone();
        if step.action >= 3 {
            for want in &step.wants {
                for output in 0..2u8 {
                    if want.outputs & (1 << output) != 0 {
                        let content = seen.world.outputs.remove(&(want.node as usize, output)).unwrap();
                        if step.action == 3 {
                            seen.world.valid_contents.remove(&content);
                        } else {
                            seen.world.outputs.insert((want.node as usize, output), content);
                        }
                    }
                }
            }
            return None;
        }
        let wanted = |want: &Want| if want.outputs == 0 { graph.all_outputs(want.node as usize) } else { want.outputs };
        let mut run = Run {
            graph,
            world: &mut seen.world,
            built: vec![],
            impure_outputs: BTreeMap::new(),
            status_built: BTreeSet::new(),
        };
        let expected_success: Vec<bool> =
            step.wants.iter().map(|want| run.realise(want.node as usize, wanted(want))).collect();
        let (mut expected_built, impure_outputs, status_built) = (run.built, run.impure_outputs, run.status_built);
        let nothing_fails = expected_success.iter().all(|success| *success);

        for want in &step.wants {
            let outputs = wanted(want);
            let present = (0..2u8)
                .filter(|output| outputs & (1 << output) != 0)
                .filter(|output| before.outputs.contains_key(&(want.node as usize, *output)))
                .count();
            seen.partly_valid_request |= outputs == 3 && present == 1;
            seen.late_validity |= present == outputs.count_ones() as usize && !expected_built.is_empty();
        }
        seen.shared_request |= step.wants.len() > 1;
        seen.cut_off |= !expected_built.is_empty() && step.wants.iter().any(|want| {
            !graph.paths_known_in_advance(want.node as usize)
                && !graph.is_dynamic(want.node as usize)
                && !status_built.contains(&(want.node as usize))
        });
        seen.impure_rebuilt |= seen.world.times_built.iter().any(|(node, times)| graph.nodes[*node].kind == IMPURE && *times > 1);
        seen.producer_ran |= expected_built.iter().any(|name| name.ends_with("producer"));

        if step.action == 1 {
            let was_valid = step.wants.iter().all(|want| {
                (0..2u8).filter(|output| wanted(want) & (1 << output) != 0).all(|output| before.outputs.contains_key(&(want.node as usize, output)))
            });
            let succeeded = outcome.thrown.is_empty() && outcome.results.iter().all(|result| result.success);
            if was_valid != succeeded {
                return Some("CheckSucceedsExactlyWhenOutputsAreValid");
            }
            for want in &step.wants {
                let name = graph.name(want.node as usize);
                if was_valid && outcome.built.iter().filter(|built| **built == name).count() != 1 {
                    return Some("CheckRunsTheBuilderOnce");
                }
            }
            return None;
        }

        //VC: rule: every wanted output is valid or an error is reported
        if !outcome.thrown.is_empty() && nothing_fails {
            return Some("NoErrorWithoutAFailingBuild");
        }
        for (index, want) in step.wants.iter().enumerate() {
            let result = outcome.results.iter().find(|result| result.want as usize == index);
            let Some(result) = result else {
                let somebody_failed = !outcome.thrown.is_empty() || outcome.results.iter().any(|result| !result.success);
                if nothing_fails || !somebody_failed || graph.configuration.keep_going {
                    return Some("EveryRequestIsAnswered");
                }
                continue;
            };
            if result.success != expected_success[index] && (result.success || nothing_fails || graph.configuration.keep_going) {
                return Some("SuccessExactlyWhenNothingNeededFails");
            }
            if !result.success {
                seen.failure_reported = true;
                if result.message.is_empty() {
                    return Some("FailureHasAMessage");
                }
                continue;
            }
            let node = want.node as usize;
            let expected_outputs: Vec<(u8, String)> = (0..2u8)
                .filter(|output| wanted(want) & (1 << output) != 0)
                .map(|output| {
                    let source = if graph.nodes[node].kind == IMPURE { &impure_outputs } else { &seen.world.outputs };
                    (output, source[&(node, output)].clone())
                })
                .collect();
            let mut actual: Vec<(u8, String)> = result.outputs.iter().map(|found| (found.output, found.content.clone())).collect();
            actual.sort();
            if actual != expected_outputs {
                return Some("ResultHoldsExactlyTheWantedOutputs");
            }
            //VC: 0 built, 1 substituted (impossible here), 2 already valid, 3 resolves to already valid
            if step.action == 0 && (result.status == 1 || (result.status == 0 && !status_built.contains(&node))) {
                return Some("StatusIsHonest");
            }
            let was_missing = (0..2u8).any(|output| wanted(want) & (1 << output) != 0 && !before.outputs.contains_key(&(node, output)));
            if step.action == 0 && step.wants.len() == 1 && was_missing && result.status != 0 {
                return Some("StatusIsHonest");
            }
        }
        //VC: a repair only promises the outputs it was asked for
        if !nothing_fails || step.action == 2 {
            return None;
        }
        //VC: rule: valid outputs are not rebuilt, and nothing is built twice in one run
        if step.action == 0 {
            let mut built = outcome.built.clone();
            built.sort();
            expected_built.sort();
            if built != expected_built {
                return Some("BuildsExactlyWhatIsMissing");
            }
        }
        //VC: rule: the store ends in the same state whatever the order and grouping of requests
        for located in &outcome.located {
            let expected = seen.world.outputs.get(&(located.node as usize, located.output)).cloned().unwrap_or_default();
            if located.content != expected {
                return Some("StoreMatchesOracle");
            }
        }
        let expected_contents = &seen.world.valid_contents;
        let mut actual_contents: BTreeSet<String> = outcome.valid_contents.iter().filter(|content| !content.starts_with("Derive") && !content.starts_with("DrvWith")).cloned().collect();
        actual_contents.remove("");
        if actual_contents != *expected_contents {
            return Some("NothingElseBecomesValid");
        }
        None
    }
}

impl History for Model {
    type Event = Event;
    type Observation = Observed;

    fn events(&self, _: &[Event], seen: &Observed, out: &mut Vec<Event>) {
        let Some(graph) = &seen.graph else {
            out.extend(self.graphs.iter().cloned().map(Event::Choose));
            return;
        };
        let last = graph.nodes.len() - 1;
        let mut wants = vec![];
        for node in 0..=last {
            for outputs in 1..=graph.all_outputs(node) {
                wants.push(Want { node: node as u8, outputs });
            }
        }
        let deletion_only = self.scope == Scope::Normal && self.total_steps == 3 && seen.steps == 1;
        for want in &wants {
            if !deletion_only && (self.scope == Scope::Normal || self.scope == Scope::Failing || seen.steps == 0) {
                out.push(Event::Do(Step { action: 0, wants: vec![*want] }));
            }
            if self.scope == Scope::Check && seen.steps == 1 {
                out.push(Event::Do(Step { action: 1, wants: vec![*want] }));
            }
            let present = graph.nodes[want.node as usize].kind != IMPURE
                && (0..2u8).filter(|output| want.outputs & (1 << output) != 0).all(|output| seen.world.outputs.contains_key(&(want.node as usize, output)));
            if self.scope == Scope::Normal && seen.steps == 1 && present {
                out.push(Event::Do(Step { action: 3, wants: vec![*want] }));
            }
            if self.scope == Scope::Repair && present {
                if seen.steps == 1 {
                    out.push(Event::Do(Step { action: 4, wants: vec![*want] }));
                }
                if seen.steps == 2 {
                    out.push(Event::Do(Step { action: 2, wants: vec![*want] }));
                }
            }
        }
        if !deletion_only && (self.scope == Scope::Normal || self.scope == Scope::Failing) {
            let all = |node: usize| Want { node: node as u8, outputs: 0 };
            out.push(Event::Do(Step { action: 0, wants: (0..=last).map(all).collect() }));
            for node in 0..=last {
                if graph.all_outputs(node) == 3 {
                    let split = vec![Want { node: node as u8, outputs: 1 }, Want { node: node as u8, outputs: 2 }];
                    out.push(Event::Do(Step { action: 0, wants: split }));
                }
            }
        }
    }

    fn replay(&self, history: &[Event]) -> Result<Observed, Disabled> {
        let mut seen = Observed::default();
        let Some(Event::Choose(graph)) = history.first() else { return Ok(seen) };
        seen.graph = Some(graph.clone());
        let steps: Vec<Step> = history[1..].iter().map(|event| match event {
            Event::Do(step) => step.clone(),
            Event::Choose(_) => unreachable!(),
        }).collect();
        if steps.is_empty() {
            return Ok(seen);
        }
        //VC: a crash of the C++ side leaves its input here
        std::fs::write(format!("/dev/shm/last-history-{}", std::process::id()), format!("{history:?}")).unwrap();
        let outcomes = ffi::replay(&graph.nodes, &graph.configuration, &steps).expect("the harness threw");
        for (step, outcome) in steps.iter().zip(&outcomes) {
            let broken = self.judge(graph, step, outcome, &mut seen);
            if self.verbose || broken.is_some() {
                println!("{step:?}\n  -> {outcome:?}\n  oracle valid outputs: {:?}\n  verdict {broken:?}", seen.world.outputs);
            }
            seen.steps += 1;
            if broken.is_some() {
                seen.broken = broken;
                break;
            }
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

//VC: every way to need a non-empty subset of the outputs of the given nodes
fn need_choices(graph: &Graph, nodes: std::ops::Range<usize>) -> Vec<Vec<Need>> {
    let mut available = vec![];
    for node in nodes {
        for output in 0..2u8 {
            if graph.all_outputs(node) & (1 << output) != 0 {
                available.push(Need { node: node as u8, output });
            }
        }
    }
    (1..1u32 << available.len())
        .map(|mask| available.iter().enumerate().filter(|(bit, _)| mask & (1 << bit) != 0).map(|(_, need)| *need).collect())
        .collect()
}

fn kinds() -> Vec<(u8, u8)> {
    vec![(0, 1), (0, 2), (1, 1), (2, 1), (2, 2), (3, 1), (3, 2), (4, 1), (4, 2), (5, 1), (5, 2)]
}

//VC: rule of the impure-derivations feature: only impure and fixed derivations may need an impure one
fn respects_purity(graph: &Graph) -> bool {
    graph.nodes.iter().all(|node| {
        node.kind == IMPURE || node.kind == FIXED || node.needs.iter().all(|need| graph.nodes[need.node as usize].kind != IMPURE)
    })
}

fn graphs_with_two_nodes(configuration: Configuration) -> Vec<Graph> {
    let mut graphs = vec![];
    for (kind, outputs) in kinds() {
        let base = Graph { nodes: vec![Node { kind, outputs, needs: vec![] }], configuration };
        for (kind, outputs) in kinds() {
            for needs in need_choices(&base, 0..1) {
                let mut graph = base.clone();
                graph.nodes.push(Node { kind, outputs, needs });
                if respects_purity(&graph) {
                    graphs.push(graph);
                }
            }
        }
    }
    graphs
}

//VC: the third node needs either the second alone or both others, and is one of the two common kinds
fn graphs_with_three_nodes(configuration: Configuration) -> Vec<Graph> {
    let mut graphs = vec![];
    for base in graphs_with_two_nodes(configuration) {
        for kind in [INPUT_ADDRESSED, FLOATING, IMPURE] {
            for nodes in [1..2, 0..2] {
                let needs = need_choices(&base, nodes).pop().unwrap();
                let mut graph = base.clone();
                graph.nodes.push(Node { kind, outputs: 1, needs });
                if respects_purity(&graph) {
                    graphs.push(graph);
                }
            }
        }
    }
    graphs
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let argument = |index: usize, default: &str| arguments.get(index).cloned().unwrap_or(default.into());
    let scope = match argument(1, "normal").as_str() {
        "normal" => Scope::Normal,
        "failing" => Scope::Failing,
        "check" => Scope::Check,
        "repair" => Scope::Repair,
        other => panic!("unknown scope {other}"),
    };
    let node_count: usize = argument(2, "2").parse().unwrap();
    let steps: usize = argument(3, "2").parse().unwrap();
    let flags = argument(4, "");
    let only_kinds = argument(5, "012345");
    let shard: Vec<usize> = argument(6, "0/1").split('/').map(|part| part.parse().unwrap()).collect();
    let configuration = Configuration {
        separate_evaluation_store: flags.contains('e'),
        reverse_names: flags.contains('r'),
        keep_going: flags.contains('k'),
        content_addressed_feature: !flags.contains('n'),
        failing_node: NOBODY,
    };
    let mut graphs = if node_count == 2 { graphs_with_two_nodes(configuration) } else { graphs_with_three_nodes(configuration) };
    if scope == Scope::Failing {
        graphs = graphs
            .into_iter()
            .flat_map(|graph| {
                (0..graph.nodes.len()).map(move |node| {
                    let mut failing = graph.clone();
                    failing.configuration.failing_node = node as u8;
                    failing
                })
            })
            .collect();
    }
    graphs.retain(|graph| graph.nodes.iter().all(|node| only_kinds.contains(&node.kind.to_string())));
    let graphs: Vec<Graph> = graphs.into_iter().enumerate().filter(|(index, _)| index % shard[1] == shard[0]).map(|(_, graph)| graph).collect();
    println!("{} graphs", graphs.len());

    ffi::nix_init();
    let verbose = std::env::var("MODEL_VERBOSE").is_ok();
    let search = klaw::history(Model { graphs, scope, total_steps: steps, verbose }, 1 + steps);
    let mut goals: Vec<(&'static str, fn(&Observed) -> bool)> = vec![];
    if only_kinds.contains('2') && scope == Scope::Normal {
        if steps > 1 {
            goals.push(("early cut-off after resolution", |seen| seen.cut_off));
        }
        if steps == 3 {
            goals.push(("request with one of two outputs valid", |seen| seen.partly_valid_request));
        }
        goals.push(("two requests in one run", |seen| seen.shared_request));
    }
    if only_kinds.contains('3') && scope == Scope::Normal && steps > 1 {
        goals.push(("impure rebuilt", |seen| seen.impure_rebuilt));
    }
    if only_kinds.contains('4') && scope == Scope::Normal {
        goals.push(("dynamic derivation produced", |seen| seen.producer_ran));
    }
    if scope == Scope::Failing {
        goals.push(("failure reported", |seen| seen.failure_reported));
    }
    let mut search = search.cover("started", |_, seen: &Observed| seen.steps > 0);
    for (name, goal) in goals {
        search = search.cover(name, move |_, seen: &Observed| goal(seen));
    }
    match search.check() {
        Ok(covered) => println!("PASS {:?}", covered.stats),
        Err(error) => {
            println!("FAIL {error}");
            std::process::exit(1);
        }
    }
}
