//VC: indented strings, checked against the rules in the manual (language/string-literals.md)
use crate::{KnownBugs, run_nix};
use klaw::{Disabled, History};

//VC: one lexical piece of the text between the two quotes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Letter,
    Space,
    ThreeSpaces,
    Tab,
    Newline,
    //VC: ${...} whose value contains its own indentation, which must survive
    Interpolation,
    //VC: ${""}, which is not whitespace even though its value is empty
    EmptyInterpolation,
    EscapedNewline,
    EscapedSpace,
    EscapedDollar,
}

const PIECES: [Piece; 10] = [
    Piece::Letter,
    Piece::Space,
    Piece::ThreeSpaces,
    Piece::Tab,
    Piece::Newline,
    Piece::Interpolation,
    Piece::EmptyInterpolation,
    Piece::EscapedNewline,
    Piece::EscapedSpace,
    Piece::EscapedDollar,
];

impl Piece {
    //VC: the nix source text of the piece
    fn source(self) -> &'static str {
        match self {
            Piece::Letter => "a",
            Piece::Space => " ",
            Piece::ThreeSpaces => "   ",
            Piece::Tab => "\t",
            Piece::Newline => "\n",
            Piece::Interpolation => "${\"X\\n  Y\"}",
            Piece::EmptyInterpolation => "${\"\"}",
            Piece::EscapedNewline => "''\\n",
            Piece::EscapedSpace => "''\\ ",
            Piece::EscapedDollar => "''$",
        }
    }

    //VC: the text the piece stands for
    fn value(self) -> &'static str {
        match self {
            Piece::Interpolation => "X\n  Y",
            Piece::EmptyInterpolation => "",
            Piece::EscapedNewline => "\n",
            Piece::EscapedSpace => " ",
            Piece::EscapedDollar => "$",
            other => other.source(),
        }
    }

    //VC: only literal spaces are indentation; tabs, escapes and interpolations are content
    fn is_indentation(self) -> bool {
        matches!(self, Piece::Space | Piece::ThreeSpaces)
    }
}

//VC: the rules of the manual, written on source lines rather than on lexer tokens
fn expected_value(pieces: &[Piece], mutation: &str) -> String {
    let mut lines: Vec<Vec<Piece>> = pieces.split(|piece| *piece == Piece::Newline).map(<[Piece]>::to_vec).collect();
    let is_blank = |line: &Vec<Piece>| line.iter().all(|piece| piece.is_indentation());
    let leading_spaces = |line: &Vec<Piece>| -> usize {
        line.iter().take_while(|piece| piece.is_indentation()).map(|piece| piece.source().len()).sum()
    };
    //VC: whitespace and newline after the opening quotes are ignored if the first line has no other text
    if lines.len() > 1 && is_blank(&lines[0]) {
        lines.remove(0);
    }
    let minimum = lines
        .iter()
        .filter(|line| mutation == "count-blank-lines" || !is_blank(line))
        .map(leading_spaces)
        .min()
        .unwrap_or(usize::MAX);
    let count = lines.len();
    let mut result = String::new();
    for (index, line) in lines.iter().enumerate() {
        let last = index + 1 == count;
        //VC: a whitespace-only line before the closing quotes contributes nothing
        if !(last && is_blank(line)) {
            let text: String = line.iter().map(|piece| piece.value()).collect();
            result.push_str(&text[minimum.min(leading_spaces(line))..]);
        }
        if !last {
            result.push('\n');
        }
    }
    result
}

//VC: trigger of the confirmed bug: the string has indentation to strip, and spaces directly follow an escaped newline
fn loses_spaces_after_escaped_newline(pieces: &[Piece]) -> bool {
    let is_blank = |line: &&[Piece]| line.iter().all(|piece| piece.is_indentation());
    let has_common_indentation =
        pieces.split(|piece| *piece == Piece::Newline).filter(|line| !is_blank(line)).all(|line| line[0].is_indentation());
    let is_space = |piece: Piece| piece.is_indentation() || piece == Piece::EscapedSpace;
    has_common_indentation
        && pieces.windows(2).any(|pair| pair[0] == Piece::EscapedNewline && is_space(pair[1]))
}

//VC: print a string the way nix does
fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t"))
}

pub struct Observation {
    pieces: Vec<Piece>,
    source: String,
    actual: Result<String, String>,
    expected: String,
    skipped: bool,
}

pub struct IndentedString {
    known_bugs: KnownBugs,
    mutation: String,
}

impl History for IndentedString {
    type Event = Piece;
    type Observation = Observation;

    fn events(&self, history: &[Piece], _: &Observation, out: &mut Vec<Piece>) {
        //VC: "   " then " " is the same source text as " " then "   "
        let after_space = history.last() == Some(&Piece::Space);
        out.extend(PIECES.iter().filter(|piece| !(after_space && **piece == Piece::ThreeSpaces)));
    }

    fn replay(&self, history: &[Piece]) -> Result<Observation, Disabled> {
        let source = format!("''{}''", history.iter().map(|piece| piece.source()).collect::<String>());
        Ok(Observation {
            pieces: history.to_vec(),
            actual: run_nix(&source, false, false),
            source,
            expected: quote(&expected_value(history, &self.mutation)),
            skipped: self.known_bugs == KnownBugs::Skip && loses_spaces_after_escaped_newline(history),
        })
    }

    fn invariant(&self, observation: &Observation) -> Result<(), &'static str> {
        let as_documented = observation.actual.as_ref() == Ok(&observation.expected);
        //VC: requiring a difference shows that the trigger is exact, so nothing else hides behind it
        if as_documented != observation.skipped {
            return Ok(());
        }
        println!(
            "source   {:?}\n  nix      {:?}\n  expected {}",
            observation.source, observation.actual, observation.expected
        );
        Err(if observation.skipped { "KnownBugTriggerIsExact" } else { "IndentationStrippedAsDocumented" })
    }
}

//VC: whether one line of the text satisfies a predicate
fn any_line(observation: &Observation, predicate: impl Fn(&[Piece]) -> bool) -> bool {
    observation.pieces.split(|piece| *piece == Piece::Newline).any(predicate)
}

//VC: check every indented string of up to `depth` pieces
pub fn run(known_bugs: KnownBugs, depth: usize, mutation: &str) {
    let model = IndentedString { known_bugs, mutation: mutation.to_string() };
    let result = klaw::history(model, depth)
        .cover("blank inner line longer than the minimum", |_, seen| {
            !seen.pieces.contains(&Piece::EscapedNewline) && seen.expected.contains("a\\n  \\n")
        })
        .cover("blank last line is dropped", |_, seen| {
            seen.pieces.len() > 2 && seen.pieces[0] == Piece::Letter && seen.pieces.last() == Some(&Piece::Space)
                && seen.expected == "\"a\\n\""
        })
        .cover("whitespace only, no newline", |_, seen| {
            !seen.pieces.is_empty() && seen.pieces.iter().all(|piece| piece.is_indentation()) && seen.expected == "\"\""
        })
        .cover("interpolation sets the minimum", |_, seen| {
            seen.pieces.contains(&Piece::Newline)
                && any_line(seen, |line| matches!(line, [Piece::Space, Piece::EmptyInterpolation, ..]))
                && any_line(seen, |line| matches!(line, [Piece::ThreeSpaces, Piece::Letter, ..]))
        })
        .cover("escaped space after stripped indentation", |_, seen| {
            any_line(seen, |line| matches!(line, [Piece::Space, Piece::EscapedSpace, Piece::Space, ..]))
        })
        .cover("escaped newline then unindented text", |_, seen| {
            seen.pieces.windows(2).any(|pair| pair == [Piece::EscapedNewline, Piece::Letter])
        })
        .cover("tab after space", |_, seen| any_line(seen, |line| matches!(line, [Piece::Space, Piece::Tab, ..])))
        .check();
    match result {
        Ok(coverage) => {
            println!("strings pass: {:?}", coverage.stats);
            for witness in &coverage.witnesses {
                println!("  cover {:?}: {:?}", witness.name, witness.path);
            }
        }
        Err(error) => println!("strings FAIL: {error}"),
    }
}
