//VC: A tiny subset of the Nix language and an evaluator for it written from the manual only:
//VC:   doc/manual/source/language/scope.md    explicit definitions replace any definition, implicit (with) ones only implicit ones
//VC:   doc/manual/source/language/syntax.md   which subexpressions each construct encloses
//VC: It is call-by-name over dictionaries: no levels, no displacements, no static environments.
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Name {
    A,
    B,
    //VC: a constant of the built-in global scope, which holds only explicit definitions
    True,
    //VC: carries the rest of the program through a construct; unique per nesting depth
    Result(u8),
    //VC: exists only in `with` sets, so that a probe can force them
    Forced,
}

impl Name {
    //VC: the spelling in nix source
    pub fn text(self) -> String {
        match self {
            Name::A => "a".into(),
            Name::B => "b".into(),
            Name::True => "true".into(),
            Name::Result(depth) => format!("r{depth}"),
            Name::Forced => "forced".into(),
        }
    }
}

#[derive(Debug)]
pub enum Expression {
    Integer(i64),
    Variable(Name),
    Throw,
    Set { recursive: bool, bindings: Rc<Vec<Binding>> },
    //VC: the same attribute set, written as two definitions of one attribute that the parser must merge
    SplitSet { first: usize, bindings: Rc<Vec<Binding>> },
    Let { bindings: Rc<Vec<Binding>>, body: Rc<Expression> },
    With { head: Rc<Expression>, body: Rc<Expression> },
    CallSimple { parameter: Name, body: Rc<Expression>, argument: Rc<Expression> },
    CallFormals { formals: Rc<Vec<(Name, Option<Rc<Expression>>)>>, whole: Option<Name>, body: Rc<Expression>, argument: Rc<Expression> },
    Select { set: Rc<Expression>, name: Name },
}

#[derive(Debug)]
pub enum Binding {
    Plain(Name, Rc<Expression>),
    Dynamic(Name, Rc<Expression>),
    Inherit(Name),
    InheritFrom(Rc<Expression>, Name),
}

impl Binding {
    //VC: the attribute this binding defines
    fn name(&self) -> Name {
        match self {
            Binding::Plain(name, _) | Binding::Dynamic(name, _) | Binding::Inherit(name) | Binding::InheritFrom(_, name) => *name,
        }
    }
    //VC: nix source for one binding
    fn text(&self) -> String {
        match self {
            Binding::Plain(name, value) => format!("{} = {}; ", name.text(), value.text()),
            Binding::Dynamic(name, value) => format!("${{\"{}\" + \"\"}} = {}; ", name.text(), value.text()),
            Binding::Inherit(name) => format!("inherit {}; ", name.text()),
            Binding::InheritFrom(source, name) => format!("inherit ({}) {}; ", source.text(), name.text()),
        }
    }
}

//VC: nix source for a run of bindings
fn bindings_text(bindings: &[Binding]) -> String {
    bindings.iter().map(Binding::text).collect()
}

impl Expression {
    //VC: nix source for the whole expression, fully parenthesised where precedence matters
    pub fn text(&self) -> String {
        match self {
            Expression::Integer(value) => value.to_string(),
            Expression::Variable(name) => name.text(),
            Expression::Throw => "throw \"boom\"".into(),
            Expression::Set { recursive, bindings } => format!("{}{{ {}}}", if *recursive { "rec " } else { "" }, bindings_text(bindings)),
            Expression::SplitSet { first, bindings } => {
                format!("{{ s = {{ {}}}; s = {{ {}}}; }}.s", bindings_text(&bindings[..*first]), bindings_text(&bindings[*first..]))
            }
            Expression::Let { bindings, body } => format!("let {}in {}", bindings_text(bindings), body.text()),
            Expression::With { head, body } => format!("with {}; {}", head.text(), body.text()),
            Expression::CallSimple { parameter, body, argument } => format!("({}: {}) ({})", parameter.text(), body.text(), argument.text()),
            Expression::CallFormals { formals, whole, body, argument } => {
                let mut parts: Vec<String> = formals
                    .iter()
                    .map(|(name, default)| match default {
                        Some(default) => format!("{} ? ({})", name.text(), default.text()),
                        None => name.text(),
                    })
                    .collect();
                parts.push("...".into());
                let at = whole.map_or(String::new(), |name| format!("@{}", name.text()));
                format!("({{ {} }}{at}: {}) ({})", parts.join(", "), body.text(), argument.text())
            }
            Expression::Select { set, name } => format!("({}).{}", set.text(), name.text()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Failure {
    Undefined(Name),
    MissingAttribute(Name),
    Boom,
    InfiniteRecursion,
    NotASet,
}

#[derive(Clone)]
pub enum Value {
    Integer(i64),
    True,
    Set(Rc<BTreeMap<Name, Definition>>),
}

//VC: a definition is an expression with its enclosing scope, or a member of a group whose members see each other
#[derive(Clone)]
pub enum Definition {
    Constant(Value),
    Expression(Rc<Expression>, Scope),
    //VC: binding number `usize` of a `let` or `rec` that extends the given scope
    Recursive(Rc<Vec<Binding>>, usize, Scope),
    //VC: binding number `usize` of a plain attribute set enclosed by the given scope
    Plain(Rc<Vec<Binding>>, usize, Scope),
    //VC: formal number `usize` falling back to its default, which sees every argument
    Default(Rc<Formals>, usize),
}

pub struct Formals {
    list: Rc<Vec<(Name, Option<Rc<Expression>>)>>,
    whole: Option<Name>,
    argument: Definition,
    supplied: Rc<BTreeMap<Name, Definition>>,
    enclosing: Scope,
}

//VC: scope.md: a dictionary from name to definition; the keys of implicit definitions are known only once a `with` set is evaluated
#[derive(Clone)]
pub struct Scope {
    explicit: Rc<BTreeMap<Name, Definition>>,
    //VC: enclosing `with` sets, outermost first
    implicit: Rc<Vec<Definition>>,
}

impl Scope {
    //VC: the built-in, global scope
    pub fn global() -> Scope {
        Scope { explicit: Rc::new(BTreeMap::from([(Name::True, Definition::Constant(Value::True))])), implicit: Rc::new(vec![]) }
    }
    //VC: an explicit definition replaces a definition of any type
    fn with_explicit(&self, added: impl IntoIterator<Item = (Name, Definition)>) -> Scope {
        let mut explicit = (*self.explicit).clone();
        explicit.extend(added);
        Scope { explicit: Rc::new(explicit), implicit: self.implicit.clone() }
    }
    //VC: an implicit definition replaces only implicit definitions
    fn with_implicit(&self, head: Definition) -> Scope {
        let mut implicit = (*self.implicit).clone();
        implicit.push(head);
        Scope { explicit: self.explicit.clone(), implicit: Rc::new(implicit) }
    }
    //VC: the definition a name has here, if any
    fn definition(&self, name: Name, fuel: u32) -> Result<Definition, Failure> {
        if let Some(found) = self.explicit.get(&name) {
            return Ok(found.clone());
        }
        for head in self.implicit.iter().rev() {
            match force(head, fuel)? {
                Value::Set(attributes) => {
                    if let Some(found) = attributes.get(&name) {
                        return Ok(found.clone());
                    }
                }
                _ => return Err(Failure::NotASet),
            }
        }
        Err(Failure::Undefined(name))
    }
}

//VC: the scope a `let` or `rec` gives to its bindings; dynamic attributes add no name (syntax.md: rec sees only static names)
fn recursive_scope(bindings: &Rc<Vec<Binding>>, enclosing: &Scope) -> Scope {
    enclosing.with_explicit(
        bindings
            .iter()
            .enumerate()
            .filter(|(_, binding)| !matches!(binding, Binding::Dynamic(..)))
            .map(|(index, binding)| (binding.name(), Definition::Recursive(bindings.clone(), index, enclosing.clone()))),
    )
}

//VC: the scope a function with formals gives to its defaults and body
fn formals_scope(formals: &Rc<Formals>) -> Scope {
    let mut added: Vec<(Name, Definition)> = formals
        .list
        .iter()
        .enumerate()
        .map(|(index, (name, _))| match formals.supplied.get(name) {
            Some(supplied) => (*name, supplied.clone()),
            None => (*name, Definition::Default(formals.clone(), index)),
        })
        .collect();
    added.extend(formals.whole.map(|name| (name, formals.argument.clone())));
    formals.enclosing.with_explicit(added)
}

//VC: evaluate binding `index`; `inner` encloses values and inherit sources, `outer` encloses plain `inherit name`
fn force_binding(bindings: &[Binding], index: usize, inner: &Scope, outer: &Scope, fuel: u32) -> Result<Value, Failure> {
    match &bindings[index] {
        Binding::Plain(_, value) | Binding::Dynamic(_, value) => evaluate(value, inner, fuel),
        Binding::Inherit(name) => evaluate(&Rc::new(Expression::Variable(*name)), outer, fuel),
        Binding::InheritFrom(source, name) => select(evaluate(source, inner, fuel)?, *name, fuel),
    }
}

//VC: evaluate a definition to weak head normal form
fn force(definition: &Definition, fuel: u32) -> Result<Value, Failure> {
    let fuel = fuel.checked_sub(1).ok_or(Failure::InfiniteRecursion)?;
    match definition {
        Definition::Constant(value) => Ok(value.clone()),
        Definition::Expression(expression, scope) => evaluate(expression, scope, fuel),
        Definition::Recursive(bindings, index, enclosing) => force_binding(bindings, *index, &recursive_scope(bindings, enclosing), enclosing, fuel),
        Definition::Plain(bindings, index, enclosing) => force_binding(bindings, *index, enclosing, enclosing, fuel),
        Definition::Default(formals, index) => evaluate(formals.list[*index].1.as_ref().expect("no default"), &formals_scope(formals), fuel),
    }
}

//VC: `set.name`
fn select(set: Value, name: Name, fuel: u32) -> Result<Value, Failure> {
    match set {
        Value::Set(attributes) => force(attributes.get(&name).ok_or(Failure::MissingAttribute(name))?, fuel),
        _ => Err(Failure::NotASet),
    }
}

//VC: evaluate an expression in its enclosing scope; running out of fuel means a definition needs itself
pub fn evaluate(expression: &Rc<Expression>, scope: &Scope, fuel: u32) -> Result<Value, Failure> {
    let fuel = fuel.checked_sub(1).ok_or(Failure::InfiniteRecursion)?;
    match &**expression {
        Expression::Integer(value) => Ok(Value::Integer(*value)),
        Expression::Variable(name) => force(&scope.definition(*name, fuel)?, fuel),
        Expression::Throw => Err(Failure::Boom),
        Expression::Set { recursive: true, bindings } => Ok(Value::Set(Rc::new(
            bindings
                .iter()
                .enumerate()
                .map(|(index, binding)| (binding.name(), Definition::Recursive(bindings.clone(), index, scope.clone())))
                .collect(),
        ))),
        Expression::Set { recursive: false, bindings } | Expression::SplitSet { bindings, .. } => Ok(Value::Set(Rc::new(
            bindings
                .iter()
                .enumerate()
                .map(|(index, binding)| (binding.name(), Definition::Plain(bindings.clone(), index, scope.clone())))
                .collect(),
        ))),
        Expression::Let { bindings, body } => evaluate(body, &recursive_scope(bindings, scope), fuel),
        Expression::With { head, body } => evaluate(body, &scope.with_implicit(Definition::Expression(head.clone(), scope.clone())), fuel),
        Expression::CallSimple { parameter, body, argument } => {
            evaluate(body, &scope.with_explicit([(*parameter, Definition::Expression(argument.clone(), scope.clone()))]), fuel)
        }
        Expression::CallFormals { formals, whole, body, argument } => {
            let supplied = match evaluate(argument, scope, fuel)? {
                Value::Set(attributes) => attributes,
                _ => return Err(Failure::NotASet),
            };
            let formals = Rc::new(Formals {
                list: formals.clone(),
                whole: *whole,
                argument: Definition::Expression(argument.clone(), scope.clone()),
                supplied,
                enclosing: scope.clone(),
            });
            evaluate(body, &formals_scope(&formals), fuel)
        }
        Expression::Select { set, name } => select(evaluate(set, scope, fuel)?, *name, fuel),
    }
}

//VC: evaluate deeply and print like nix does
pub fn print(value: Value, fuel: u32) -> Result<String, Failure> {
    Ok(match value {
        Value::Integer(value) => value.to_string(),
        Value::True => "true".into(),
        Value::Set(attributes) => {
            let mut text = String::from("{ ");
            for (name, definition) in attributes.iter() {
                text += &format!("{} = {}; ", name.text(), print(force(definition, fuel)?, fuel)?);
            }
            text + "}"
        }
    })
}

//VC: names that no explicit definition covers and that no `with` could supply; statically scoped, so found without evaluating
pub fn statically_undefined(expression: &Expression, known: &BTreeSet<Name>, inside_with: bool, found: &mut BTreeSet<Name>) {
    let visit_bindings = |bindings: &[Binding], inner: &BTreeSet<Name>, found: &mut BTreeSet<Name>| {
        for binding in bindings {
            match binding {
                Binding::Plain(_, value) | Binding::Dynamic(_, value) | Binding::InheritFrom(value, _) => {
                    statically_undefined(value, inner, inside_with, found)
                }
                Binding::Inherit(name) => statically_undefined(&Expression::Variable(*name), known, inside_with, found),
            }
        }
    };
    let extended = |bindings: &[Binding]| {
        let mut inner = known.clone();
        inner.extend(bindings.iter().filter(|binding| !matches!(binding, Binding::Dynamic(..))).map(Binding::name));
        inner
    };
    match expression {
        Expression::Integer(_) | Expression::Throw => {}
        Expression::Variable(name) => {
            if !inside_with && !known.contains(name) {
                found.insert(*name);
            }
        }
        Expression::Set { recursive: true, bindings } => visit_bindings(bindings, &extended(bindings), found),
        Expression::Set { recursive: false, bindings } | Expression::SplitSet { bindings, .. } => visit_bindings(bindings, known, found),
        Expression::Let { bindings, body } => {
            let inner = extended(bindings);
            visit_bindings(bindings, &inner, found);
            statically_undefined(body, &inner, inside_with, found);
        }
        Expression::With { head, body } => {
            statically_undefined(head, known, inside_with, found);
            statically_undefined(body, known, true, found);
        }
        Expression::CallSimple { parameter, body, argument } => {
            statically_undefined(argument, known, inside_with, found);
            let mut inner = known.clone();
            inner.insert(*parameter);
            statically_undefined(body, &inner, inside_with, found);
        }
        Expression::CallFormals { formals, whole, body, argument } => {
            statically_undefined(argument, known, inside_with, found);
            let mut inner = known.clone();
            inner.extend(formals.iter().map(|(name, _)| *name).chain(*whole));
            for (_, default) in formals.iter() {
                if let Some(default) = default {
                    statically_undefined(default, &inner, inside_with, found);
                }
            }
            statically_undefined(body, &inner, inside_with, found);
        }
        Expression::Select { set, .. } => statically_undefined(set, known, inside_with, found),
    }
}
