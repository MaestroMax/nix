//VC: Model 1: one call of a set-pattern function. The state is the pattern plus the argument set; each event adds
//VC: one formal, one passed attribute or one flag. The oracle follows doc/manual/source/language/syntax.md "Functions".
use crate::ffi;
use klaw::{Disabled, Explore, Machine};

pub const FORMAL_NAMES: [&str; 3] = ["a", "b", "c"];
const PASSED_NAMES: [&str; 4] = ["a", "b", "c", "d"];
const OBSERVED_NAMES: [&str; 5] = ["a", "b", "c", "d", "whole"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormalShape {
    Absent,
    Required,
    DefaultConstant,
    //VC: `? x` where x is a, b or c: possibly itself, another formal, or an outer variable
    DefaultVariable(usize),
    //VC: `? whole.x` where x is a or d
    DefaultFromWhole(usize),
}
use FormalShape::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Passed {
    Missing,
    Number,
    Throws,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArgumentForm {
    Literal,
    //VC: several `//` layers whose lower layers hold stale values
    Layered,
    ListToAttributes,
    NotASet,
    ThrowsWhenForced,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FormalsCall {
    pub formals: [FormalShape; 3],
    pub ellipsis: bool,
    pub whole_named: bool,
    pub passed: [Passed; 4],
    pub form: ArgumentForm,
}

#[derive(Clone, Debug)]
pub enum Event {
    AddFormal(usize, FormalShape),
    AddEllipsis,
    NameWhole,
    Pass(usize, Passed),
    Build(ArgumentForm),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expected {
    Bound(String),
    //VC: any one of these messages is correct; the manual does not rank them
    Rejected(Vec<String>),
}

impl FormalsCall {
    //VC: a pattern with no formals and a literal empty argument set
    pub fn empty() -> Self {
        FormalsCall { formals: [Absent; 3], ellipsis: false, whole_named: false, passed: [Passed::Missing; 4], form: ArgumentForm::Literal }
    }

    //VC: the function under test; outer variables of the same names reveal a wrong scope lookup
    pub fn function_source(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (index, shape) in self.formals.iter().enumerate() {
            let name = FORMAL_NAMES[index];
            match shape {
                Absent => {}
                Required => parts.push(name.into()),
                DefaultConstant => parts.push(format!("{name} ? {}", 21 + index)),
                DefaultVariable(target) => parts.push(format!("{name} ? {}", FORMAL_NAMES[*target])),
                DefaultFromWhole(target) => parts.push(format!("{name} ? whole.{}", PASSED_NAMES[*target])),
            }
        }
        if self.ellipsis {
            parts.push("...".into());
        }
        let whole = if self.whole_named { "whole@" } else { "" };
        format!(
            "let a = 31; b = 32; c = 33; d = 34; whole = {{ a = 41; }}; in {whole}{{ {} }}: [ a b c d whole ]",
            parts.join(", ")
        )
    }

    pub fn argument_source(&self) -> String {
        let value = |index: usize| match self.passed[index] {
            Passed::Throws => format!("(throw \"thrown {}\")", PASSED_NAMES[index]),
            _ => format!("{}", 11 + index),
        };
        let present: Vec<usize> = (0..4).filter(|&index| self.passed[index] != Passed::Missing).collect();
        match self.form {
            ArgumentForm::Literal => {
                let body: String = present.iter().map(|&index| format!("{} = {}; ", PASSED_NAMES[index], value(index))).collect();
                format!("{{ {body}}}")
            }
            ArgumentForm::Layered => {
                let stale: String = present.iter().map(|&index| format!("{} = 90; ", PASSED_NAMES[index])).collect();
                let layers: String =
                    present.iter().rev().map(|&index| format!(" // {{ {} = {}; }}", PASSED_NAMES[index], value(index))).collect();
                format!("{{ {stale}}}{layers}")
            }
            ArgumentForm::ListToAttributes => {
                let body: String = present
                    .iter()
                    .map(|&index| {
                        let name = PASSED_NAMES[index];
                        format!("{{ name = \"{name}\"; value = {}; }} {{ name = \"{name}\"; value = 90; }} ", value(index))
                    })
                    .collect();
                format!("builtins.listToAttrs [ {body}]")
            }
            ArgumentForm::NotASet => "5".into(),
            ArgumentForm::ThrowsWhenForced => "throw \"thrown argument\"".into(),
        }
    }

    //VC: the value of a passed attribute, or the failure seen when it is forced
    fn passed_value(&self, index: usize) -> Option<String> {
        match self.passed[index] {
            Passed::Missing => None,
            Passed::Number => Some((11 + index).to_string()),
            Passed::Throws => Some(format!("<error: thrown {}>", PASSED_NAMES[index])),
        }
    }

    //VC: "All bindings introduced by the function are in scope in the entire function expression", defaults included
    fn variable(&self, index: usize, being_forced: &mut Vec<usize>) -> String {
        if index >= 3 || self.formals[index] == Absent {
            return (31 + index).to_string();
        }
        if let Some(value) = self.passed_value(index) {
            return value;
        }
        if being_forced.contains(&index) {
            return "<error: infinite recursion encountered>".into();
        }
        being_forced.push(index);
        let value = match self.formals[index] {
            Absent | Required => unreachable!("rejected before the body runs"),
            DefaultConstant => (21 + index).to_string(),
            DefaultVariable(target) => self.variable(target, being_forced),
            DefaultFromWhole(target) if self.whole_named => self
                .passed_value(target)
                .unwrap_or_else(|| format!("<error: attribute '{}' missing>", PASSED_NAMES[target])),
            DefaultFromWhole(0) => "41".into(),
            DefaultFromWhole(target) => format!("<error: attribute '{}' missing>", PASSED_NAMES[target]),
        };
        being_forced.pop();
        value
    }

    //VC: `whole@` is "the argument as passed", without defaults
    fn whole(&self) -> String {
        if !self.whole_named {
            return "{ a=41 }".into();
        }
        let body: String =
            (0..4).filter_map(|index| self.passed_value(index).map(|value| format!(" {}={value}", PASSED_NAMES[index]))).collect();
        format!("{{{body} }}")
    }

    pub fn missing(&self) -> Vec<usize> {
        (0..3).filter(|&index| self.formals[index] == Required && self.passed[index] == Passed::Missing).collect()
    }

    pub fn unexpected(&self) -> Vec<usize> {
        if self.ellipsis {
            return Vec::new();
        }
        (0..4).filter(|&index| self.passed[index] != Passed::Missing && (index == 3 || self.formals[index] == Absent)).collect()
    }

    pub fn expected(&self) -> Expected {
        match self.form {
            ArgumentForm::NotASet => return Expected::Rejected(vec!["error: expected a set but found an integer: 5".into()]),
            ArgumentForm::ThrowsWhenForced => return Expected::Rejected(vec!["error: thrown argument".into()]),
            _ => {}
        }
        let mut messages = Vec::new();
        for index in self.missing() {
            messages.push(format!("error: function 'anonymous lambda' called without required argument '{}'", FORMAL_NAMES[index]));
        }
        for index in self.unexpected() {
            messages.push(format!("error: function 'anonymous lambda' called with unexpected argument '{}'", PASSED_NAMES[index]));
        }
        if !messages.is_empty() {
            return Expected::Rejected(messages);
        }
        let observed: String = OBSERVED_NAMES
            .iter()
            .enumerate()
            .map(|(index, _)| format!(" {}", if index == 4 { self.whole() } else { self.variable(index, &mut Vec::new()) }))
            .collect();
        Expected::Bound(format!("[{observed} ]"))
    }
}

impl Machine for FormalsCall {
    type Event = Event;
    type Output = ();

    fn step(&mut self, event: Event, _: &mut Vec<()>) -> Result<(), Disabled> {
        match event {
            Event::AddFormal(index, shape) if self.formals[index] == Absent => self.formals[index] = shape,
            Event::AddEllipsis if !self.ellipsis => self.ellipsis = true,
            Event::NameWhole if !self.whole_named => self.whole_named = true,
            Event::Pass(index, passed) if self.passed[index] == Passed::Missing => self.passed[index] = passed,
            Event::Build(form) if self.form == ArgumentForm::Literal => self.form = form,
            _ => return Err(Disabled),
        }
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let function = self.function_source();
        let argument = self.argument_source();
        let actual = ffi::call_in_groups(&function, &[&argument], &[1]);
        let expected = self.expected();
        let (matches, rule) = match &expected {
            Expected::Bound(value) => (*value == actual, "BindsAsDocumented"),
            Expected::Rejected(messages) => (messages.contains(&actual), "RejectsWithTheRightError"),
        };
        if matches {
            return Ok(());
        }
        println!("  ({function}) ({argument})\n    actual   {actual}\n    expected {expected:?}");
        Err(rule)
    }
}

impl Explore for FormalsCall {
    fn events(&self, out: &mut Vec<Event>) {
        //VC: after a non-set argument its attributes do not matter
        let is_set = !matches!(self.form, ArgumentForm::NotASet | ArgumentForm::ThrowsWhenForced);
        for index in 0..3 {
            for shape in [
                Required,
                DefaultConstant,
                DefaultVariable(0),
                DefaultVariable(1),
                DefaultVariable(2),
                DefaultFromWhole(0),
                DefaultFromWhole(3),
            ] {
                out.push(Event::AddFormal(index, shape));
            }
        }
        out.extend([Event::AddEllipsis, Event::NameWhole]);
        if is_set {
            for index in 0..4 {
                out.extend([Event::Pass(index, Passed::Number), Event::Pass(index, Passed::Throws)]);
            }
        }
        let untouched = self.passed == [Passed::Missing; 4];
        if untouched {
            out.extend([ArgumentForm::NotASet, ArgumentForm::ThrowsWhenForced].map(Event::Build));
        }
        out.extend([ArgumentForm::Layered, ArgumentForm::ListToAttributes].map(Event::Build));
    }

    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}
