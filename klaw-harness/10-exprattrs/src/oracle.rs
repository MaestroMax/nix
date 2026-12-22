//VC: Reference semantics, written from the nix manual (syntax.md: attribute sets, recursive sets, let, inherit),
//VC: rl-0.13 (scope of `inherit (e)` in rec) and the prose comments and tests about `__overrides`:
//VC:  - rec/let: every statically declared name is in scope for all right-hand sides, null and dynamic names are not
//VC:  - inherit x        means x = x taken from the ENCLOSING scope
//VC:  - inherit (e) x    means x = e.x with e in the scope of the set itself
//VC:  - __overrides (rec only, static only) replaces or adds attributes, and references see the replacement
//VC:  - dynamic attributes apply after rec and __overrides; null is skipped; a repeated name is an error
use crate::source::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

type ErrorKind = &'static str;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Enclosing,
    Own,
}

//VC: an unevaluated expression with its scope and the source line of the attribute it is bound to
#[derive(Clone, Debug)]
struct Delayed {
    expression: Expression,
    scope: Scope,
    line: usize,
}

enum Evaluated {
    Integer(u32),
    Text(Name),
    Null,
    Set(BTreeMap<Name, Delayed>),
}

//VC: one value object, for detecting that it needs itself
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueIdentity {
    Declared(Name),
    Overriding(Name),
}

pub struct Oracle<'a> {
    source: &'a AttributeSetSource,
    //VC: true: a bare variable inside `__overrides` sees overridden values like any other reference
    //VC: false: accept nix's behaviour, where it is an alias of the value from before overriding
    coherent_overrides: bool,
    //VC: outcome of forcing `__overrides`, None while it is being forced or when there is none
    overriding: Option<BTreeMap<Name, Delayed>>,
    override_error: Option<ErrorKind>,
    in_progress: RefCell<Vec<ValueIdentity>>,
}

impl<'a> Oracle<'a> {
    pub fn new(source: &'a AttributeSetSource, coherent_overrides: bool) -> Self {
        let mut oracle = Oracle {
            source,
            coherent_overrides,
            overriding: None,
            override_error: None,
            in_progress: RefCell::new(vec![]),
        };
        if source.container == Container::Recursive
            && source.declares(Name::Overrides)
            && !source.has_duplicate()
            && !oracle.has_undefined_variable()
        {
            match oracle.declared(Name::Overrides) {
                Ok(Evaluated::Set(attributes)) => oracle.overriding = Some(attributes),
                Ok(_) => oracle.override_error = Some("expected a set"),
                Err(kind) => oracle.override_error = Some(kind),
            }
        }
        oracle
    }

    pub fn replaced_names(&self) -> Vec<Name> {
        self.overriding.iter().flat_map(|names| names.keys()).filter(|name| self.source.declares(**name)).copied().collect()
    }

    pub fn added_names(&self) -> Vec<Name> {
        self.overriding.iter().flat_map(|names| names.keys()).filter(|name| !self.source.declares(**name)).copied().collect()
    }

    //VC: the first dynamic name that is already taken
    pub fn dynamic_collision(&self) -> Option<Name> {
        if self.source.has_duplicate() || self.has_undefined_variable() || self.override_error.is_some() {
            return None;
        }
        self.assemble().err().and_then(|(_, name)| name)
    }

    //VC: the scope that right-hand sides of this set see
    fn own_scope(&self) -> Scope {
        if self.source.container == Container::Plain { Scope::Enclosing } else { Scope::Own }
    }

    //VC: a static check in nix: only C is missing from the enclosing scope, and only static names enter the own scope
    fn has_undefined_variable(&self) -> bool {
        fn mentions_c(expression: &Expression) -> bool {
            match expression {
                Expression::Reference(name) | Expression::DelayedReference(name) => *name == Name::C,
                Expression::Set(attributes) => attributes.iter().any(|(_, value)| mentions_c(value)),
                Expression::Update(left, right) => mentions_c(left) || mentions_c(right),
                _ => false,
            }
        }
        let own_has_c = self.own_scope() == Scope::Own && self.source.declares(Name::C);
        self.source.definitions.iter().any(|definition| match definition {
            Definition::Static(_, value) => !own_has_c && mentions_c(value),
            Definition::Inherit(names) => names.contains(&Name::C),
            Definition::InheritFrom(from, _) => !own_has_c && mentions_c(from),
            Definition::Dynamic(name, value) => !own_has_c && (mentions_c(name) || mentions_c(value)),
        })
    }

    //VC: evaluate a value object unless it is already being evaluated
    fn guarded(&self, identity: ValueIdentity, compute: impl FnOnce() -> Result<Evaluated, ErrorKind>) -> Result<Evaluated, ErrorKind> {
        if self.in_progress.borrow().contains(&identity) {
            return Err("infinite recursion");
        }
        self.in_progress.borrow_mut().push(identity);
        let result = compute();
        self.in_progress.borrow_mut().pop();
        result
    }

    //VC: value of the enclosing scope
    fn enclosing(&self, name: Name) -> Result<Evaluated, ErrorKind> {
        let (_, value) = outer_scope().into_iter().find(|(known, _)| *known == name).ok_or("undefined variable")?;
        self.evaluate(&Delayed { expression: value, scope: Scope::Enclosing, line: 1 })
    }

    //VC: line of the definition that declares a name
    fn declaration(&self, name: Name) -> (usize, &'a Definition) {
        let index = self.source.definitions.iter().position(|d| AttributeSetSource::declared_by(d).contains(&name)).unwrap();
        (index + 3, &self.source.definitions[index])
    }

    //VC: value of a statically declared name as written, ignoring that `__overrides` may replace the name itself
    fn declared(&self, name: Name) -> Result<Evaluated, ErrorKind> {
        self.guarded(ValueIdentity::Declared(name), || match self.declaration(name).1 {
            Definition::Static(_, value) => {
                self.evaluate(&Delayed { expression: value.clone(), scope: self.own_scope(), line: self.declaration(name).0 })
            }
            Definition::Inherit(_) => self.enclosing(name),
            Definition::InheritFrom(from, _) => {
                let line = self.declaration(name).0;
                match self.evaluate(&Delayed { expression: from.clone(), scope: self.own_scope(), line })? {
                    Evaluated::Set(attributes) => self.evaluate(attributes.get(&name).ok_or("attribute missing")?),
                    _ => Err("expected a set"),
                }
            }
            Definition::Dynamic(..) => unreachable!(),
        })
    }

    //VC: value of a name after overriding
    fn bound(&self, name: Name) -> Result<Evaluated, ErrorKind> {
        match self.overriding.as_ref().and_then(|attributes| attributes.get(&name)) {
            Some(replacement) => self.overridden(name, replacement),
            None => self.declared(name),
        }
    }

    //VC: value of one attribute of `__overrides`
    fn overridden(&self, name: Name, replacement: &Delayed) -> Result<Evaluated, ErrorKind> {
        match &replacement.expression {
            Expression::Reference(target)
                if !self.coherent_overrides && replacement.scope == Scope::Own && self.source.declares(*target) =>
            {
                self.declared(*target)
            }
            _ => self.guarded(ValueIdentity::Overriding(name), || self.evaluate(replacement)),
        }
    }

    fn evaluate(&self, delayed: &Delayed) -> Result<Evaluated, ErrorKind> {
        let nested = |expression: &Expression| Delayed { expression: expression.clone(), ..*delayed };
        match &delayed.expression {
            Expression::Integer(value) => Ok(Evaluated::Integer(*value)),
            Expression::Text(name) => Ok(Evaluated::Text(*name)),
            Expression::Null => Ok(Evaluated::Null),
            Expression::Reference(name) | Expression::DelayedReference(name) => {
                if delayed.scope == Scope::Own && self.source.declares(*name) {
                    self.bound(*name)
                } else {
                    self.enclosing(*name)
                }
            }
            Expression::Set(attributes) => {
                Ok(Evaluated::Set(attributes.iter().map(|(name, value)| (*name, nested(value))).collect()))
            }
            Expression::Update(left, right) => match (self.evaluate(&nested(left))?, self.evaluate(&nested(right))?) {
                (Evaluated::Set(mut merged), Evaluated::Set(winning)) => {
                    merged.extend(winning);
                    Ok(Evaluated::Set(merged))
                }
                _ => Err("expected a set"),
            },
        }
    }

    //VC: text of a value with nested sets forced, errors shown in place
    fn describe(&self, value: Result<Evaluated, ErrorKind>) -> String {
        match value {
            Err(kind) => format!("!{kind}"),
            Ok(Evaluated::Integer(value)) => value.to_string(),
            Ok(Evaluated::Text(name)) => format!("\"{}\"", spelling(name, self.source.name_order)),
            Ok(Evaluated::Null) => "null".into(),
            Ok(Evaluated::Set(attributes)) => {
                let mut parts: Vec<(&str, String)> = attributes
                    .iter()
                    .map(|(name, delayed)| {
                        (spelling(*name, self.source.name_order), self.describe(self.overridden(*name, delayed)))
                    })
                    .collect();
                parts.sort();
                format!("{{{}}}", parts.iter().map(|(name, text)| format!("{name}={text};")).collect::<String>())
            }
        }
    }

    //VC: every attribute of the finished set as text and line; an error carries the colliding dynamic name, if any
    fn assemble(&self) -> Result<BTreeMap<Name, (String, usize)>, (ErrorKind, Option<Name>)> {
        let mut result = BTreeMap::new();
        for name in self.source.definitions.iter().flat_map(AttributeSetSource::declared_by) {
            result.insert(name, (self.describe(self.bound(name)), self.declaration(name).0));
        }
        for (name, replacement) in self.overriding.iter().flatten() {
            result.insert(*name, (self.describe(self.overridden(*name, replacement)), replacement.line));
        }
        for (index, definition) in self.source.definitions.iter().enumerate() {
            let Definition::Dynamic(name_expression, value) = definition else { continue };
            let within_set = |expression: &Expression| Delayed { expression: expression.clone(), scope: self.own_scope(), line: index + 3 };
            let name = match self.evaluate(&within_set(name_expression)).map_err(|kind| (kind, None))? {
                Evaluated::Null => continue,
                Evaluated::Text(name) => name,
                _ => return Err(("expected a string", None)),
            };
            if result.contains_key(&name) {
                return Err(("dynamic attribute already defined", Some(name)));
            }
            result.insert(name, (self.describe(self.evaluate(&within_set(value))), index + 3));
        }
        Ok(result)
    }


    //VC: what nix should answer: the shim's text format, or the kind of the error
    pub fn predict(&self) -> Result<String, ErrorKind> {
        if self.source.has_duplicate() {
            return Err("attribute already defined");
        }
        if self.has_undefined_variable() {
            return Err("undefined variable");
        }
        if let Some(kind) = self.override_error {
            return Err(kind);
        }
        let result = self.assemble().map_err(|(kind, _)| kind)?;
        let mut parts: Vec<(&str, String)> = result
            .into_iter()
            .map(|(name, (text, line))| {
                let let_line = 3 + self.source.definitions.len();
                let line = if self.source.container == Container::LetIn { let_line } else { line };
                (spelling(name, self.source.name_order), format!("{text}@{line}"))
            })
            .collect();
        parts.sort();
        //VC: nix documents that an empty set has no position
        let set_line = match self.source.container {
            _ if self.source.definitions.is_empty() => 0,
            Container::LetIn => 3 + self.source.definitions.len(),
            _ => 2,
        };
        Ok(format!("{set_line};{}", parts.iter().map(|(name, text)| format!("{name}={text};")).collect::<String>()))
    }
}

//VC: kind of a nix error message
pub fn error_kind(message: &str) -> ErrorKind {
    let kinds: [(&str, ErrorKind); 7] = [
        ("dynamic attribute", "dynamic attribute already defined"),
        ("undefined variable", "undefined variable"),
        ("infinite recursion", "infinite recursion"),
        ("expected a string", "expected a string"),
        ("expected a set", "expected a set"),
        ("already defined", "attribute already defined"),
        ("missing", "attribute missing"),
    ];
    kinds.iter().find(|(fragment, _)| message.contains(fragment)).map_or("unrecognised error", |(_, kind)| kind)
}

//VC: replace each in-place error message of the shim's text by its kind
pub fn normalize_errors(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('!') {
        out += &rest[..=start];
        rest = &rest[start + 1..];
        let end = rest.find(['@', ';']).unwrap_or(rest.len());
        out += error_kind(&rest[..end]);
        rest = &rest[end..];
    }
    out + rest
}

//VC: drop every "@line" and the leading line of the set
pub fn without_lines(text: &str) -> String {
    let after_set_line = text.split_once(';').map_or("", |(_, rest)| rest);
    let mut skipping = false;
    after_set_line.chars().filter(|character| {
        if *character == '@' {
            skipping = true;
        } else if !character.is_ascii_digit() {
            skipping = false;
        }
        !skipping
    }).collect()
}
