//VC: the attribute names of the model. A, B and C get different real names per symbol order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Name {
    A,
    B,
    C,
    Source,
    DynamicName,
    Overrides,
}

//VC: a tiny expression language, enough to tell aliases, thunks and literals apart
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Expression {
    Integer(u32),
    Text(Name),
    Null,
    //VC: a bare variable, which ExprVar::maybeThunk may resolve early
    Reference(Name),
    //VC: the same variable behind an `if`, which always becomes a thunk
    DelayedReference(Name),
    Set(Vec<(Name, Expression)>),
    Update(Box<Expression>, Box<Expression>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Container {
    Plain,
    Recursive,
    LetIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Definition {
    Static(Name, Expression),
    Inherit(Vec<Name>),
    InheritFrom(Expression, Vec<Name>),
    Dynamic(Expression, Expression),
}

//VC: one attribute set (or let) literal as the user would write it
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AttributeSetSource {
    pub container: Container,
    pub name_order: usize,
    pub definitions: Vec<Definition>,
}

use Definition::{Dynamic, Inherit, InheritFrom, Static};
use Expression::{DelayedReference, Integer, Null, Reference, Set, Text, Update};
use Name::{A, B, C, DynamicName, Overrides, Source};

//VC: every definition the environment may add. Integers are unique so a wrong binding is visible.
pub fn alphabet() -> Vec<Definition> {
    vec![
        Static(A, Integer(1)),
        Static(B, Integer(2)),
        Static(C, Integer(3)),
        Static(A, Reference(B)),
        Static(B, Reference(A)),
        Static(A, DelayedReference(B)),
        Static(B, DelayedReference(A)),
        Static(A, Reference(A)),
        Static(B, Reference(C)),
        Static(DynamicName, Text(B)),
        Static(DynamicName, Null),
        Static(Source, Set(vec![(A, Integer(31)), (C, Integer(33))])),
        Inherit(vec![A]),
        Inherit(vec![B, A]),
        Inherit(vec![C]),
        InheritFrom(Reference(Source), vec![A]),
        InheritFrom(Reference(Source), vec![B, C]),
        InheritFrom(Set(vec![(B, Reference(A))]), vec![B]),
        Static(Overrides, Set(vec![])),
        Static(Overrides, Set(vec![(A, Integer(51))])),
        Static(Overrides, Set(vec![(C, Integer(53))])),
        Static(Overrides, Set(vec![(A, Reference(B))])),
        Static(Overrides, Set(vec![(A, DelayedReference(B)), (B, Integer(52))])),
        Static(Overrides, Set(vec![(B, Reference(A)), (A, Integer(51))])),
        Static(Overrides, Set(vec![(Source, Set(vec![(A, Integer(41)), (B, Integer(42))]))])),
        Static(Overrides, Set(vec![(DynamicName, Text(A))])),
        Static(Overrides, Update(
            Box::new(Set(vec![(C, Integer(83)), (A, Integer(81))])),
            Box::new(Set(vec![(A, Integer(51)), (B, Integer(52))])),
        )),
        Static(Overrides, Integer(7)),
        Static(Overrides, Set(vec![(Overrides, Integer(8))])),
        Inherit(vec![Overrides]),
        InheritFrom(Reference(Source), vec![Overrides]),
        Dynamic(Text(A), Integer(201)),
        Dynamic(Text(B), Reference(A)),
        Dynamic(Text(C), DelayedReference(B)),
        Dynamic(Null, Integer(205)),
        Dynamic(Reference(DynamicName), Integer(206)),
        Dynamic(Reference(A), Integer(207)),
        Dynamic(Text(Overrides), Set(vec![(A, Integer(208))])),
    ]
}

//VC: what the enclosing scope defines; C is deliberately absent
pub fn outer_scope() -> Vec<(Name, Expression)> {
    vec![
        (A, Integer(10)),
        (B, Integer(20)),
        (DynamicName, Text(C)),
        (Source, Set(vec![
            (A, Integer(100)),
            (B, Integer(200)),
            (C, Integer(300)),
            (Overrides, Set(vec![(A, Integer(71))])),
        ])),
        (Overrides, Set(vec![(B, Integer(61))])),
    ]
}

//VC: names with symbol ids below and above that of `__overrides`, see StaticEvalSymbols::preallocate
const NAMES_BELOW: [&str; 3] = ["type", "meta", "name"];
const NAMES_ABOVE: [&str; 3] = ["file", "line", "column"];

//VC: real spelling of a name. The 24 orders are all relative symbol-id orders of A, B, C and __overrides.
pub fn spelling(name: Name, name_order: usize) -> &'static str {
    let position = match name {
        A => 0,
        B => 1,
        C => 2,
        Source => return "src",
        DynamicName => return "dyn",
        Overrides => return "__overrides",
    };
    let mut remaining = vec![0, 1, 2, 3];
    let mut rest = name_order;
    let ranks: Vec<usize> = [6, 2, 1, 1].iter().map(|weight| {
        let picked = remaining.remove(rest / weight);
        rest %= weight;
        picked
    }).collect();
    let overrides_rank = ranks[3];
    if ranks[position] < overrides_rank {
        NAMES_BELOW[ranks[position]]
    } else {
        NAMES_ABOVE[ranks[position] - overrides_rank - 1]
    }
}

//VC: nix source text of an expression
fn render_expression(expression: &Expression, name_order: usize) -> String {
    match expression {
        Integer(value) => value.to_string(),
        Text(name) => format!("\"{}\"", spelling(*name, name_order)),
        Null => "null".into(),
        Reference(name) => spelling(*name, name_order).into(),
        DelayedReference(name) => format!("if true then {} else 0", spelling(*name, name_order)),
        Set(attributes) => format!("{{ {}}}", attributes.iter().map(|(name, value)| {
            format!("{} = {}; ", spelling(*name, name_order), render_expression(value, name_order))
        }).collect::<String>()),
        Update(left, right) => {
            format!("{} // {}", render_expression(left, name_order), render_expression(right, name_order))
        }
    }
}

impl AttributeSetSource {
    //VC: names this definition declares statically
    pub fn declared_by(definition: &Definition) -> Vec<Name> {
        match definition {
            Static(name, _) => vec![*name],
            Inherit(names) | InheritFrom(_, names) => names.clone(),
            Dynamic(..) => vec![],
        }
    }

    pub fn declares(&self, name: Name) -> bool {
        self.definitions.iter().any(|definition| Self::declared_by(definition).contains(&name))
    }

    pub fn dynamic_count(&self) -> usize {
        self.definitions.iter().filter(|definition| matches!(definition, Dynamic(..))).count()
    }

    //VC: first name declared twice, a parse error
    pub fn has_duplicate(&self) -> bool {
        let mut seen = vec![];
        self.definitions.iter().flat_map(Self::declared_by).any(|name| {
            let repeated = seen.contains(&name);
            seen.push(name);
            repeated
        })
    }

    //VC: environment assumptions: no text after a parse error, no merging of two set literals (parser's job),
    //VC: no dynamic attributes in let (a parse error covered by nix's own tests), statics in alphabet order unless asked
    pub fn accepts(&self, added: &Definition, every_textual_order: bool) -> bool {
        if self.has_duplicate() || (self.container == Container::LetIn && matches!(added, Dynamic(..))) {
            return false;
        }
        if let Static(name, Set(_)) = added {
            if self.definitions.iter().any(|earlier| matches!(earlier, Static(other, Set(_)) if other == name)) {
                return false;
            }
        }
        if every_textual_order || matches!(added, Dynamic(..)) {
            return true;
        }
        let rank = |wanted: &Definition| alphabet().iter().position(|known| known == wanted).unwrap();
        self.definitions.last().is_none_or(|last| !matches!(last, Dynamic(..)) && rank(last) <= rank(added))
    }

    //VC: outer scope on line 1, opening brace on line 2, definition number i on line 3 + i
    pub fn render(&self) -> String {
        let order = self.name_order;
        let mut text = "let ".to_string();
        for (name, value) in outer_scope() {
            text += &format!("{} = {}; ", spelling(name, order), render_expression(&value, order));
        }
        text += match self.container {
            Container::Plain => "in\n{\n",
            Container::Recursive => "in\nrec {\n",
            Container::LetIn => "in\nlet\n",
        };
        for definition in &self.definitions {
            text += &match definition {
                Static(name, value) => format!("{} = {};\n", spelling(*name, order), render_expression(value, order)),
                Inherit(names) => format!("inherit {};\n", self.spell_all(names)),
                InheritFrom(source, names) => {
                    format!("inherit ({}) {};\n", render_expression(source, order), self.spell_all(names))
                }
                Dynamic(name, value) => {
                    //VC: `"" +` keeps the parser from folding a literal name into a static attribute
                    let prefix = if matches!(name, Text(_)) { "\"\" + " } else { "" };
                    format!("${{{prefix}{}}} = {};\n", render_expression(name, order), render_expression(value, order))
                }
            };
        }
        if self.container == Container::LetIn {
            let mut names: Vec<Name> = self.definitions.iter().flat_map(Self::declared_by).collect();
            names.sort();
            names.dedup();
            text += &format!("in {{ inherit {}; ", self.spell_all(&names));
        }
        text + "}"
    }

    fn spell_all(&self, names: &[Name]) -> String {
        names.iter().map(|name| spelling(*name, self.name_order)).collect::<Vec<_>>().join(" ")
    }
}
