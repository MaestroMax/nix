use crate::ffi::{Operation, View};

//VC: which rules are already known to fail, so the search can look past them
pub struct Rules {
    pub known: Vec<String>,
    pub latest_references_win: bool,
    pub with_files: bool,
}

impl Rules {
    pub fn is_known(&self, rule: &str) -> bool {
        self.known.iter().any(|known| known == rule)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    None,
    UnknownReference,
    Cycle,
    InUse,
    Conflict,
}

impl Failure {
    //VC: a batch can be wrong in two ways at once, so an unknown reference may also be reported for a cycle
    pub fn matches(self, outcome: u8) -> bool {
        match self {
            Failure::None => outcome == 0 || outcome == 6,
            Failure::UnknownReference => outcome == 1,
            Failure::Cycle => outcome == 2,
            Failure::InUse => outcome == 3,
            Failure::Conflict => outcome == 5,
        }
    }
}

impl Operation {
    //VC: two paths of one batch refer to each other, so the batch alone already shows the cycle
    pub fn is_cyclic_batch(&self) -> bool {
        self.kind == 2 && self.references & (1 << self.other) != 0 && self.other_references & (1 << self.path) != 0
    }
}

//VC: the oracle: which paths are valid, what they refer to, and what is known about them
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Graph {
    valid: u8,
    references: [u8; 3],
    content: [u8; 3],
    signatures: [u8; 3],
    files: u8,
    realisation: Option<(u8, u8)>,
    duplicate_realisations: bool,
}

impl Graph {
    pub fn from_view(view: &View, files: u8) -> Graph {
        Graph {
            valid: view.valid,
            references: view.references,
            content: view.content,
            signatures: view.signatures,
            files,
            realisation: (view.realisation_rows > 0).then_some((view.realisation_outputs, view.realisation_signatures)),
            duplicate_realisations: view.realisation_rows > 1,
        }
    }

    pub fn is_valid(&self, path: u8) -> bool {
        self.valid & (1 << path) != 0
    }

    pub fn valid_count(&self) -> u32 {
        self.valid.count_ones()
    }

    pub fn edges(&self) -> u32 {
        (0..3).map(|path| (self.references[path] & !(1 << path)).count_ones()).sum()
    }

    fn referrers(&self, path: u8) -> u8 {
        (0..3u8).filter(|from| self.references[*from as usize] & (1 << path) != 0).fold(0, |mask, from| mask | 1 << from)
    }

    pub fn referrers_are_inverse(&self, view: &View) -> bool {
        (0..3u8).all(|path| view.referrers[path as usize] == self.referrers(path))
    }

    pub fn agrees_with(&self, view: &View) -> bool {
        self.valid == view.valid && self.references == view.references && self.content == view.content && self.signatures == view.signatures
    }

    pub fn has_dangling_reference(&self) -> bool {
        self.references.iter().any(|references| references & !self.valid != 0)
    }

    //VC: repeatedly drop paths that refer to nothing that is left; what cannot be dropped lies on or above a cycle
    pub fn has_cycle(&self) -> bool {
        let mut left = self.valid;
        for _ in 0..3 {
            for path in 0..3u8 {
                if self.references[path as usize] & left & !(1 << path) == 0 {
                    left &= !(1 << path);
                }
            }
        }
        left != 0
    }

    pub fn has_missing_files(&self) -> bool {
        self.valid & !self.files != 0
    }

    fn remove(&mut self, path: u8) {
        self.valid &= !(1 << path);
        self.references[path as usize] = 0;
        self.content[path as usize] = 0;
        self.signatures[path as usize] = 0;
    }

    fn write(&mut self, path: u8, references: u8, rules: &Rules) {
        let index = path as usize;
        self.valid |= 1 << path;
        self.files |= (rules.with_files as u8) << path;
        self.references[index] = if rules.latest_references_win { references } else { self.references[index] | references };
        self.content[index] = 1 + references;
        self.signatures[index] = 0;
    }

    //VC: the state after the operation, or why it has to fail
    pub fn apply(&self, operation: &Operation, rules: &Rules) -> Result<Graph, Failure> {
        let mut next = self.clone();
        let path = operation.path;
        match operation.kind {
            1 | 2 => {
                next.write(path, operation.references, rules);
                if operation.kind == 2 {
                    next.write(operation.other, operation.other_references, rules);
                }
                if next.has_dangling_reference() {
                    return Err(Failure::UnknownReference);
                }
                //VC: once a missing check is known, look for other differences
                let known = if operation.is_cyclic_batch() { "NoCycles" } else { "NoCyclesWithOlderEdges" };
                if next.has_cycle() && !rules.is_known(known) && !rules.is_known("NoCycles") {
                    return Err(Failure::Cycle);
                }
            }
            3 => {
                if self.referrers(path) & !(1 << path) != 0 {
                    return Err(Failure::InUse);
                }
                next.remove(path);
            }
            4 if self.is_valid(path) => next.signatures[path as usize] |= 1 << operation.references,
            4 => return Err(Failure::UnknownReference),
            5 => next.files &= !(1 << path),
            6 => {
                for _ in 0..3 {
                    for path in 0..3u8 {
                        if next.is_valid(path) && next.files & (1 << path) == 0 && next.referrers(path) & !(1 << path) == 0 {
                            next.remove(path);
                        }
                    }
                }
            }
            7 => {
                let (outputs, signatures) = (1 << path, 1 << operation.references);
                match self.realisation {
                    Some((old, _)) if old != outputs => return Err(Failure::Conflict),
                    Some((_, old)) => next.realisation = Some((outputs, old | signatures)),
                    None => next.realisation = Some((outputs, signatures)),
                }
            }
            other => panic!("unknown operation {other}"),
        }
        Ok(next)
    }

    //VC: as apply, but a failure leaves the state unchanged
    pub fn settle(&self, operation: &Operation, rules: &Rules) -> (Graph, Failure) {
        match self.apply(operation, rules) {
            Ok(next) => (next, Failure::None),
            Err(failure) => (self.clone(), failure),
        }
    }
}
