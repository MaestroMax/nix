//VC: a small lazy language and a call-by-need reference interpreter, written from
//VC: doc/manual/source/language/evaluation.md ("call by need ... the result of evaluation is preserved, in values, in
//VC: let bindings, in function parameters") and from the documentation of builtins.tryEval, seq and throw.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub type Name = u8;

//VC: abstract syntax; every variant is one klaw event
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Term {
    One,
    Variable(Name),
    Throw,
    Lambda(Name, Rc<Term>),
    Attempt(Rc<Term>),
    Event(Rc<Term>),
    Call(Rc<Term>, Rc<Term>),
    Sequence(Rc<Term>, Rc<Term>),
    Plus(Rc<Term>, Rc<Term>),
    Let(Name, Rc<Term>, Rc<Term>),
    With(Name, Rc<Term>, Rc<Term>),
    LetBoth(Rc<Term>, Rc<Term>, Rc<Term>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Failure {
    Thrown(usize),
    Cycle,
    Overflow,
    Mismatch,
}

#[derive(Clone)]
pub enum Value {
    Integer(i64),
    Closure(Name, Rc<Term>, usize, Environment),
}

pub enum CellState {
    Delayed(Rc<Term>, usize, Environment),
    Busy,
    Done(Value),
    Failed(Failure),
}

pub type Slot = Rc<RefCell<CellState>>;

pub enum Scope {
    Lexical(Name, RefCell<Option<Slot>>, Environment),
    Dynamic(Name, Slot, Environment),
}

pub type Environment = Option<Rc<Scope>>;

//VC: which interesting situations a run went through, for cover goals
#[derive(Clone, Copy, Debug, Default)]
pub struct Situations {
    pub reused_result: bool,
    pub reused_failure: bool,
    pub caught: bool,
    pub cycle: bool,
    pub overflow: bool,
    pub unused_failure: bool,
    pub dynamic_lookup: bool,
}

pub struct Interpreter {
    pub events: RefCell<Vec<usize>>,
    pub situations: Cell<Situations>,
    slots: RefCell<Vec<Slot>>,
    depth: Cell<usize>,
}

const CALL_DEPTH_LIMIT: usize = 60;

impl Term {
    //VC: number of labels (nodes) below and including this one
    pub fn size(&self) -> usize {
        1 + match self {
            Term::One | Term::Variable(_) | Term::Throw => 0,
            Term::Lambda(_, body) | Term::Attempt(body) | Term::Event(body) => body.size(),
            Term::Call(first, second)
            | Term::Sequence(first, second)
            | Term::Plus(first, second)
            | Term::Let(_, first, second)
            | Term::With(_, first, second) => first.size() + second.size(),
            Term::LetBoth(first, second, body) => first.size() + second.size() + body.size(),
        }
    }

    //VC: are all variables bound? bound is a bit set of names
    pub fn closed(&self, bound: u8) -> bool {
        match self {
            Term::One | Term::Throw => true,
            Term::Variable(name) => bound & (1 << name) != 0,
            Term::Lambda(name, body) => body.closed(bound | 1 << name),
            Term::Attempt(body) | Term::Event(body) => body.closed(bound),
            Term::Call(first, second) | Term::Sequence(first, second) | Term::Plus(first, second) => {
                first.closed(bound) && second.closed(bound)
            }
            Term::Let(name, value, body) => value.closed(bound | 1 << name) && body.closed(bound | 1 << name),
            Term::With(name, value, body) => value.closed(bound) && body.closed(bound | 1 << name),
            Term::LetBoth(first, second, body) => first.closed(3) && second.closed(3) && body.closed(3),
        }
    }

    //VC: does any subterm satisfy the predicate?
    pub fn any(&self, predicate: &dyn Fn(&Term) -> bool) -> bool {
        predicate(self)
            || match self {
                Term::One | Term::Variable(_) | Term::Throw => false,
                Term::Lambda(_, body) | Term::Attempt(body) | Term::Event(body) => body.any(predicate),
                Term::Call(first, second)
                | Term::Sequence(first, second)
                | Term::Plus(first, second)
                | Term::Let(_, first, second)
                | Term::With(_, first, second) => first.any(predicate) || second.any(predicate),
                Term::LetBoth(first, second, body) => {
                    first.any(predicate) || second.any(predicate) || body.any(predicate)
                }
            }
    }
}

impl Interpreter {
    //VC: fresh interpreter
    pub fn new() -> Self {
        Interpreter {
            events: RefCell::default(),
            situations: Cell::default(),
            slots: RefCell::default(),
            depth: Cell::new(0),
        }
    }

    fn note(&self, change: impl Fn(&mut Situations)) {
        let mut situations = self.situations.get();
        change(&mut situations);
        self.situations.set(situations);
    }

    fn delay(&self, term: &Rc<Term>, label: usize, environment: &Environment) -> Slot {
        let slot = Rc::new(RefCell::new(CellState::Delayed(term.clone(), label, environment.clone())));
        self.slots.borrow_mut().push(slot.clone());
        slot
    }

    //VC: evaluate a delayed value at most once, and remember success and failure alike
    pub fn force(&self, slot: &Slot) -> Result<Value, Failure> {
        let previous = std::mem::replace(&mut *slot.borrow_mut(), CellState::Busy);
        match previous {
            CellState::Done(value) => {
                self.note(|situations| situations.reused_result = true);
                *slot.borrow_mut() = CellState::Done(value.clone());
                Ok(value)
            }
            CellState::Failed(failure) => {
                self.note(|situations| situations.reused_failure = true);
                *slot.borrow_mut() = CellState::Failed(failure);
                Err(failure)
            }
            CellState::Busy => {
                self.note(|situations| situations.cycle = true);
                Err(Failure::Cycle)
            }
            CellState::Delayed(term, label, environment) => {
                let result = self.evaluate(&term, label, &environment);
                *slot.borrow_mut() = match &result {
                    Ok(value) => CellState::Done(value.clone()),
                    Err(failure) => CellState::Failed(*failure),
                };
                result
            }
        }
    }

    //VC: lexical bindings win over with, whatever the nesting
    fn lookup(&self, name: Name, environment: &Environment) -> Slot {
        for dynamic in [false, true] {
            let mut scope = environment;
            while let Some(current) = scope {
                scope = match &**current {
                    Scope::Lexical(bound, slot, outer) => {
                        if !dynamic && *bound == name {
                            return slot.borrow().clone().unwrap();
                        }
                        outer
                    }
                    Scope::Dynamic(bound, slot, outer) => {
                        if dynamic && *bound == name {
                            self.note(|situations| situations.dynamic_lookup = true);
                            return slot.clone();
                        }
                        outer
                    }
                };
            }
        }
        panic!("only closed terms are evaluated")
    }

    //VC: evaluate to weak head normal form; label is the preorder position of the term in the program
    pub fn evaluate(&self, term: &Rc<Term>, label: usize, environment: &Environment) -> Result<Value, Failure> {
        match &**term {
            Term::One => Ok(Value::Integer(1)),
            Term::Throw => Err(Failure::Thrown(label)),
            Term::Variable(name) => self.force(&self.lookup(*name, environment)),
            Term::Lambda(name, body) => Ok(Value::Closure(*name, body.clone(), label + 1, environment.clone())),
            Term::Attempt(body) => match self.evaluate(body, label + 1, environment) {
                Err(Failure::Thrown(_)) => {
                    self.note(|situations| situations.caught = true);
                    Ok(Value::Integer(9))
                }
                other => other,
            },
            Term::Event(body) => {
                self.events.borrow_mut().push(label);
                self.evaluate(body, label + 1, environment)
            }
            Term::Call(function, argument) => {
                let called = self.evaluate(function, label + 1, environment)?;
                let Value::Closure(name, body, body_label, outer) = called else {
                    return Err(Failure::Mismatch);
                };
                let slot = self.delay(argument, label + 1 + function.size(), environment);
                if self.depth.get() == CALL_DEPTH_LIMIT {
                    self.note(|situations| situations.overflow = true);
                    return Err(Failure::Overflow);
                }
                self.depth.set(self.depth.get() + 1);
                let inner = Some(Rc::new(Scope::Lexical(name, RefCell::new(Some(slot)), outer)));
                let result = self.evaluate(&body, body_label, &inner);
                self.depth.set(self.depth.get() - 1);
                result
            }
            Term::Sequence(first, second) => {
                self.evaluate(first, label + 1, environment)?;
                self.evaluate(second, label + 1 + first.size(), environment)
            }
            Term::Plus(first, second) => {
                let Value::Integer(left) = self.evaluate(first, label + 1, environment)? else {
                    return Err(Failure::Mismatch);
                };
                let Value::Integer(right) = self.evaluate(second, label + 1 + first.size(), environment)? else {
                    return Err(Failure::Mismatch);
                };
                Ok(Value::Integer(left + right))
            }
            Term::Let(name, value, body) => {
                let scope = Rc::new(Scope::Lexical(*name, RefCell::new(None), environment.clone()));
                let inner = Some(scope.clone());
                self.bind(&scope, value, label + 1, &inner);
                self.evaluate(body, label + 1 + value.size(), &inner)
            }
            Term::With(name, value, body) => {
                let slot = self.delay(value, label + 1, environment);
                let inner = Some(Rc::new(Scope::Dynamic(*name, slot, environment.clone())));
                self.evaluate(body, label + 1 + value.size(), &inner)
            }
            Term::LetBoth(first, second, body) => {
                let outer = Rc::new(Scope::Lexical(0, RefCell::new(None), environment.clone()));
                let scope = Rc::new(Scope::Lexical(1, RefCell::new(None), Some(outer.clone())));
                let inner = Some(scope.clone());
                self.bind(&outer, first, label + 1, &inner);
                self.bind(&scope, second, label + 1 + first.size(), &inner);
                self.evaluate(body, label + 1 + first.size() + second.size(), &inner)
            }
        }
    }

    fn bind(&self, scope: &Rc<Scope>, value: &Rc<Term>, label: usize, environment: &Environment) {
        if let Scope::Lexical(_, slot, _) = &**scope {
            *slot.borrow_mut() = Some(self.delay(value, label, environment));
        }
    }

    //VC: run a whole program; returns the same text as force_twice in shim.cc
    pub fn run(&self, program: &Rc<Term>) -> String {
        let result = match self.evaluate(program, 0, &None) {
            Ok(Value::Integer(number)) => format!("int {number}"),
            Ok(Value::Closure(..)) => "function".into(),
            Err(Failure::Thrown(label)) => format!("throw {label}"),
            Err(Failure::Cycle) => "cycle".into(),
            Err(Failure::Overflow) => "overflow".into(),
            Err(Failure::Mismatch) => "mismatch".into(),
        };
        let unused = self.slots.borrow().iter().any(|slot| match &*slot.borrow() {
            CellState::Delayed(term, ..) => **term == Term::Throw,
            _ => false,
        });
        self.note(|situations| situations.unused_failure |= unused);
        let events: Vec<String> = self.events.borrow().iter().map(|label| label.to_string()).collect();
        //VC: let scopes point at slots that point back at the scope; empty the slots so memory is freed
        for slot in self.slots.borrow_mut().drain(..) {
            *slot.borrow_mut() = CellState::Busy;
        }
        format!("{result};{};{result};", events.join(" "))
    }
}

//VC: how a call is written; all of these mean the same program
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallStyle {
    //VC: f a b
    Plain,
    //VC: ((f a) b)
    Grouped,
    //VC: b |> (f a)
    PipeInto,
    //VC: f a <| b
    PipeFrom,
    //VC: the function is hidden in "let in", so the parser cannot merge the argument lists
    Unmerged,
    //VC: builtins.head (map f [ a ]), so the call is a delayed application value (tApp) instead of an ExprCall
    DelayedApplication,
}

pub const CALL_STYLES: [CallStyle; 6] = [
    CallStyle::Plain,
    CallStyle::Grouped,
    CallStyle::PipeInto,
    CallStyle::PipeFrom,
    CallStyle::Unmerged,
    CallStyle::DelayedApplication,
];

const NAMES: [&str; 2] = ["x", "y"];

//VC: write a term as nix source; operands are always in parentheses unless atomic or a merged call head
pub fn render(term: &Term, label: usize, style: CallStyle, out: &mut String) {
    use std::fmt::Write;
    match term {
        Term::One => out.push('1'),
        Term::Variable(name) => out.push_str(NAMES[*name as usize]),
        Term::Throw => write!(out, "(throw \"{label}\")").unwrap(),
        Term::Lambda(name, body) => {
            write!(out, "({}: ", NAMES[*name as usize]).unwrap();
            render(body, label + 1, style, out);
            out.push(')');
        }
        Term::Attempt(body) => {
            out.push_str("(let result = builtins.tryEval ");
            render(body, label + 1, style, out);
            out.push_str("; in if result.success then result.value else 9)");
        }
        Term::Event(body) => {
            write!(out, "(__event {label} ").unwrap();
            render(body, label + 1, style, out);
            out.push(')');
        }
        Term::Call(function, argument) => {
            let argument_label = label + 1 + function.size();
            match style {
                CallStyle::Plain => {
                    out.push('(');
                    render_plain_call(function, argument, label, out);
                    out.push(')');
                }
                CallStyle::Grouped => {
                    out.push('(');
                    render(function, label + 1, style, out);
                    out.push(' ');
                    render(argument, argument_label, style, out);
                    out.push(')');
                }
                CallStyle::PipeInto => {
                    out.push('(');
                    render(argument, argument_label, style, out);
                    out.push_str(" |> ");
                    render(function, label + 1, style, out);
                    out.push(')');
                }
                CallStyle::PipeFrom => {
                    out.push('(');
                    render(function, label + 1, style, out);
                    out.push_str(" <| ");
                    render(argument, argument_label, style, out);
                    out.push(')');
                }
                CallStyle::Unmerged => {
                    out.push_str("((let in ");
                    render(function, label + 1, style, out);
                    out.push_str(") ");
                    render(argument, argument_label, style, out);
                    out.push(')');
                }
                CallStyle::DelayedApplication => {
                    out.push_str("(builtins.head (map ");
                    render(function, label + 1, style, out);
                    out.push_str(" [ ");
                    render(argument, argument_label, style, out);
                    out.push_str(" ]))");
                }
            }
        }
        Term::Sequence(first, second) => {
            out.push_str("(builtins.seq ");
            render(first, label + 1, style, out);
            out.push(' ');
            render(second, label + 1 + first.size(), style, out);
            out.push(')');
        }
        Term::Plus(first, second) => {
            out.push('(');
            render(first, label + 1, style, out);
            out.push_str(" + ");
            render(second, label + 1 + first.size(), style, out);
            out.push(')');
        }
        Term::Let(name, value, body) => {
            write!(out, "(let {} = ", NAMES[*name as usize]).unwrap();
            render(value, label + 1, style, out);
            out.push_str("; in ");
            render(body, label + 1 + value.size(), style, out);
            out.push(')');
        }
        Term::With(name, value, body) => {
            write!(out, "(with {{ {} = ", NAMES[*name as usize]).unwrap();
            render(value, label + 1, style, out);
            out.push_str("; }; ");
            render(body, label + 1 + value.size(), style, out);
            out.push(')');
        }
        Term::LetBoth(first, second, body) => {
            out.push_str("(let x = ");
            render(first, label + 1, style, out);
            out.push_str("; y = ");
            render(second, label + 1 + first.size(), style, out);
            out.push_str("; in ");
            render(body, label + 1 + first.size() + second.size(), style, out);
            out.push(')');
        }
    }
}

//VC: "f a b" with no parentheses around the function part
fn render_plain_call(function: &Term, argument: &Term, label: usize, out: &mut String) {
    if let Term::Call(inner_function, inner_argument) = function {
        render_plain_call(inner_function, inner_argument, label + 1, out);
    } else {
        render(function, label + 1, CallStyle::Plain, out);
    }
    out.push(' ');
    render(argument, label + 1 + function.size(), CallStyle::Plain, out);
}
