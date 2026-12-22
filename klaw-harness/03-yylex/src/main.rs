mod oracle;

use klaw::{Disabled, Explore, Machine};
use oracle::{Deviation, Manual, ManualResult, ManualToken, Outcome, line_and_column};
use std::time::Instant;

#[cxx::bridge]
mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        Character,
        Identifier,
        Keyword,
        Operator,
        Integer,
        Float,
        Uri,
        LookupPath,
        Path,
        HomePath,
        PathEnd,
        Text,
        IndentedText,
        IndentedOpen,
        IndentedClose,
        InterpolationOpen,
        ReplBindings,
        Unknown,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Token {
        kind: Kind,
        text: Vec<u8>,
        integer: i64,
        float_bits: u64,
        begin: i32,
        end: i32,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Documentation {
        position: i32,
        begin: i32,
        end: i32,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct LexResult {
        tokens: Vec<Token>,
        documentation: Vec<Documentation>,
        error: String,
        error_line: u32,
        error_column: u32,
        final_offset: i32,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn lex(source: &[u8], repl_bindings: bool, pipe_operators: bool) -> LexResult;
        fn evaluate(source: &str) -> Result<String>;
        fn lex_benchmark(source: &[u8], passes: u32, pipe_operators: bool) -> f64;
        fn position_table_wrap() -> String;
        fn lex_count(source: &[u8], pipe_operators: bool) -> u64;
    }
}
use ffi::Kind;

//VC: one family of sources: every sequence of up to `limit` fragments after `prefix`
#[derive(Debug)]
struct Concern {
    name: &'static str,
    prefix: &'static str,
    fragments: &'static [&'static str],
    limit: usize,
    pipe_operators: bool,
    //VC: shapes that must be reached, named by what the oracle sees
    goals: &'static [(&'static str, fn(&[u8], &ManualResult) -> bool)],
}

//VC: a source text under construction, one fragment per step
#[derive(Clone, Copy, Debug)]
struct Context {
    concern: &'static Concern,
    deviations: &'static [Deviation],
}

#[derive(Clone, Debug)]
struct SourceText {
    fragments: Vec<u8>,
    context: Context,
}

//VC: the context is constant during a run, so only the fragments identify a state
impl PartialEq for SourceText {
    fn eq(&self, other: &Self) -> bool {
        self.fragments == other.fragments
    }
}
impl Eq for SourceText {}
impl std::hash::Hash for SourceText {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.fragments.hash(hasher);
    }
}

impl SourceText {
    fn source(&self) -> Vec<u8> {
        let concern = self.context.concern;
        let mut source = concern.prefix.as_bytes().to_vec();
        for index in &self.fragments {
            source.extend_from_slice(concern.fragments[*index as usize].as_bytes());
        }
        source
    }

    fn manual(&self, source: &[u8]) -> ManualResult {
        Manual::lex(source, self.context.deviations, self.context.concern.pipe_operators)
    }
}

//VC: the common shape of both lexers: neighbouring text pieces joined, path text joined to its path
#[derive(Clone, Debug, PartialEq)]
struct Joined {
    kind: Kind,
    text: Vec<u8>,
    integer: i64,
    float_bits: u64,
    begin: usize,
    end: usize,
}

fn join(tokens: impl Iterator<Item = Joined>) -> Vec<Joined> {
    let mut joined: Vec<Joined> = Vec::new();
    for token in tokens {
        if let Some(last) = joined.last_mut() {
            let same_text = matches!(token.kind, Kind::Text | Kind::IndentedText) && last.kind == token.kind;
            let path_text = token.kind == Kind::Text && matches!(last.kind, Kind::Path | Kind::HomePath);
            if same_text || path_text {
                last.text.extend_from_slice(&token.text);
                last.end = token.end;
                continue;
            }
        }
        joined.push(token);
    }
    joined
}

fn joined_real(tokens: &[ffi::Token]) -> Vec<Joined> {
    join(tokens.iter().map(|t| Joined {
        kind: t.kind,
        text: t.text.clone(),
        integer: t.integer,
        float_bits: t.float_bits,
        begin: t.begin as usize,
        end: t.end as usize,
    }))
}

fn joined_manual(tokens: &[ManualToken]) -> Vec<Joined> {
    join(tokens.iter().map(|t| Joined {
        kind: t.kind,
        text: t.text.clone(),
        integer: t.integer,
        float_bits: t.float_bits,
        begin: t.begin,
        end: t.end,
    }))
}

//VC: compare one run of yylex with the oracle; the first broken rule wins
fn compare(source: &[u8], real: &ffi::LexResult, manual: &ManualResult, deviations: &[Deviation]) -> Result<(), &'static str> {
    //VC: every offset lies inside the source
    let inside = |offset: i32| offset >= 0 && offset as usize <= source.len();
    if !real.tokens.iter().all(|t| inside(t.begin) && inside(t.end) && t.begin <= t.end) || !inside(real.final_offset) {
        return Err("LocationsInsideSource");
    }

    let expected = joined_manual(&manual.tokens);
    let actual = joined_real(&real.tokens);
    let same_token = |a: &Joined, b: &Joined| {
        a.kind == b.kind && a.text == b.text && a.integer == b.integer && a.float_bits == b.float_bits
    };
    //VC: the oracle works character by character, so before a NUL error it may have seen a few more pieces of text
    let error_expected = matches!(manual.outcome, Outcome::NulInString(..));
    let comparable = if error_expected {
        expected.iter().rposition(|t| !matches!(t.kind, Kind::Text | Kind::IndentedText)).map_or(0, |last| last + 1)
    } else {
        expected.len()
    };
    if real.error.is_empty() != (manual.outcome == Outcome::Complete) {
        return Err("SameErrorOrNot");
    }
    if actual.len() < comparable
        || (!error_expected && actual.len() != comparable)
        || !actual.iter().zip(&expected[..comparable]).all(|(a, b)| same_token(a, b))
    {
        return Err("TokensMatchManual");
    }

    let tolerate_end = deviations.contains(&Deviation::PathAtEndOfFileLocation);
    let ends_in_path = expected.last().is_some_and(|t| t.kind == Kind::PathEnd && t.end == source.len());
    let mut documented = manual.tokens.iter();
    for (index, (a, b)) in actual.iter().zip(&expected[..comparable]).enumerate() {
        if b.kind == Kind::PathEnd {
            //VC: a zero-width token: only its end is meaningful
            if a.end != b.end && !(tolerate_end && ends_in_path && index + 1 == expected.len()) {
                return Err("TokenLocations");
            }
        } else if (a.begin, a.end) != (b.begin, b.end) {
            return Err("TokenLocations");
        }
        //VC: a lambda starts with an identifier or a brace; that position must know the preceding doc comment
        if b.kind == Kind::Identifier || (b.kind == Kind::Character && b.text == b"{") {
            let wanted = documented.find(|t| t.begin == b.begin && t.kind == b.kind).unwrap().documentation;
            let found = real.documentation.iter().find(|d| d.position as usize == b.begin);
            let found = found.map(|d| (d.begin as usize, d.end as usize));
            if found != wanted && index + 1 != actual.len() {
                return Err("DocumentationAttached");
            }
        }
    }

    let line_column = (real.error_line, real.error_column);
    let points_at = |offset: usize| source.contains(&0) || line_column == line_and_column(source, offset);
    match manual.outcome {
        Outcome::Complete => {
            if real.final_offset as usize != manual.final_offset && !(tolerate_end && ends_in_path) {
                return Err("FinalLocationIsEndOfSource");
            }
        }
        Outcome::TrailingSlash(offset) => {
            if real.error != "path has a trailing slash" {
                return Err("ErrorMessage");
            }
            if !points_at(offset) && !(tolerate_end && offset == source.len()) {
                return Err("ErrorPosition");
            }
        }
        Outcome::NulInString(begin, end) => {
            if !real.error.contains("because it contains null bytes") {
                return Err("ErrorMessage");
            }
            if !source.contains(&b'\n') && !source.contains(&b'\r') {
                let offset = line_column.1 as usize - 1;
                if offset < begin || offset > end {
                    return Err("ErrorPosition");
                }
            }
        }
        Outcome::InvalidInteger(offset) | Outcome::InvalidFloat(offset) | Outcome::PipeDisabled(offset) => {
            let message = match manual.outcome {
                Outcome::InvalidInteger(_) => "invalid integer",
                Outcome::InvalidFloat(_) => "invalid float",
                _ => "experimental Nix feature 'pipe-operators' is disabled",
            };
            if !real.error.starts_with(message) {
                return Err("ErrorMessage");
            }
            if !points_at(offset) {
                return Err("ErrorPosition");
            }
        }
    }
    Ok(())
}

impl Machine for SourceText {
    type Event = u8;
    type Output = ();

    fn step(&mut self, fragment: u8, _: &mut Vec<()>) -> Result<(), Disabled> {
        if self.fragments.len() == self.context.concern.limit {
            return Err(Disabled);
        }
        self.fragments.push(fragment);
        Ok(())
    }

    fn invariant(&self) -> Result<(), &'static str> {
        let source = self.source();
        let manual = self.manual(&source);
        let real = ffi::lex(&source, false, self.context.concern.pipe_operators);
        compare(&source, &real, &manual, self.context.deviations)?;
        //VC: REPL mode adds one zero-width token in front and changes nothing else
        if self.context.concern.name == "nesting" && !source.is_empty() {
            let repl = ffi::lex(&source, true, self.context.concern.pipe_operators);
            let marker = repl.tokens.first().is_some_and(|t| t.kind == Kind::ReplBindings && t.begin == 0 && t.end == 0);
            if !marker || repl.tokens[1..] != real.tokens[..] || repl.error != real.error {
                return Err("ReplModeOnlyAddsMarker");
            }
        }
        Ok(())
    }
}

impl Explore for SourceText {
    fn events(&self, out: &mut Vec<u8>) {
        if self.fragments.len() < self.context.concern.limit {
            out.extend(0..self.context.concern.fragments.len() as u8);
        }
    }
    fn quiet(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

fn has(result: &ManualResult, kind: Kind, text: &[u8]) -> bool {
    joined_manual(&result.tokens).iter().any(|t| t.kind == kind && t.text == text)
}
fn has_kind(result: &ManualResult, kind: Kind) -> bool {
    result.tokens.iter().any(|t| t.kind == kind)
}
fn depth_of(result: &ManualResult, kind: Kind) -> usize {
    result.tokens.iter().filter(|t| t.kind == kind).count()
}

const CONCERNS: &[Concern] = &[
    Concern {
        name: "quoted",
        prefix: "\"",
        fragments: &["$", "{", "}", "\"", "\\", "n", "x"],
        limit: 7,
        pipe_operators: true,
        goals: &[
            ("dollar before closing quote", |s, r| s.ends_with(b"x$\"") && has(r, Kind::Text, b"x$")),
            ("double dollar curly is text", |_, r| has(r, Kind::Text, b"$${")),
            ("escaped dollar curly", |s, r| s.starts_with(b"\"\\${") && has(r, Kind::Text, b"${")),
            ("dollar then escape", |s, _| s.starts_with(b"\"$\\\"x\"")),
            ("escape cut off by end of file", |s, r| s.ends_with(b"\\") && r.outcome == Outcome::Complete && s.len() == 4),
            ("text after interpolation", |_, r| has_kind(r, Kind::InterpolationOpen) && has(r, Kind::Text, b"x") && has(r, Kind::Character, b"}")),
        ],
    },
    Concern {
        name: "quoted lines",
        prefix: "\"",
        fragments: &["\\", "\r", "\n", "r", "t", "$", "\0", "\""],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("carriage return line feed", |s, r| s.starts_with(b"\"\r\n\"") && has(r, Kind::Text, b"\n")),
            ("lone carriage return", |s, r| s.starts_with(b"\"\r\"") && has(r, Kind::Text, b"\n")),
            ("written carriage return", |_, r| has(r, Kind::Text, b"\r")),
            ("NUL in string", |_, r| matches!(r.outcome, Outcome::NulInString(..))),
        ],
    },
    Concern {
        name: "indented",
        prefix: "''",
        fragments: &["$", "{", "}", "'", "\\", "n", " "],
        limit: 7,
        pipe_operators: true,
        goals: &[
            ("escaped dollar curly", |_, r| has(r, Kind::IndentedText, b"${")),
            ("escaped quotes", |s, r| s.starts_with(b"'''''''") && has(r, Kind::IndentedText, b"''") && has_kind(r, Kind::IndentedClose)),
            ("double dollar curly is text", |_, r| has(r, Kind::IndentedText, b"$${")),
            ("dollar before closing", |s, r| s.starts_with(b"'' $''") && has(r, Kind::IndentedText, b" $")),
            ("quote before interpolation", |s, r| s.starts_with(b"'''${") || (has(r, Kind::IndentedText, b" '") && has_kind(r, Kind::InterpolationOpen))),
            ("escaped newline", |_, r| has(r, Kind::IndentedText, b"\n")),
        ],
    },
    Concern {
        name: "indented lines",
        prefix: "''",
        fragments: &["'", "\\", "\n", "\r", " ", "\t", "\0"],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("blank first line dropped", |_, r| r.tokens.first().is_some_and(|t| t.end > 3)),
            ("carriage return first", |s, r| s.starts_with(b"''\r\n") && has_kind(r, Kind::IndentedClose)),
            ("NUL in string", |_, r| matches!(r.outcome, Outcome::NulInString(..))),
        ],
    },
    Concern {
        name: "paths",
        prefix: "",
        fragments: &["a", "/", ".", "~", "${", "}", " ", ":"],
        limit: 7,
        pipe_operators: true,
        goals: &[
            ("path with interpolation in the middle", |s, r| s.starts_with(b"a/${a}a") && has_kind(r, Kind::PathEnd)),
            ("trailing slash", |_, r| matches!(r.outcome, Outcome::TrailingSlash(_))),
            ("trailing slash after interpolation", |s, r| s.contains(&b'}') && matches!(r.outcome, Outcome::TrailingSlash(_))),
            ("home path", |_, r| has_kind(r, Kind::HomePath) && has_kind(r, Kind::PathEnd)),
            ("home path interpolated at once", |s, r| s.starts_with(b"~/${a}") && has_kind(r, Kind::PathEnd)),
            ("update operator", |_, r| has(r, Kind::Operator, b"//")),
            ("double slash inside a path", |_, r| has(r, Kind::Path, b"./a//a")),
            ("path inside a path", |_, r| depth_of(r, Kind::PathEnd) == 2 && r.tokens.last().unwrap().kind == Kind::PathEnd),
        ],
    },
    Concern {
        name: "words",
        prefix: "",
        fragments: &["a", ":", "/", "<", ">", "'", "-", "1", "_"],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("uri", |_, r| has_kind(r, Kind::Uri)),
            ("uri with quotes", |_, r| has(r, Kind::Uri, b"a:''")),
            ("lookup path with two parts", |_, r| has(r, Kind::LookupPath, b"<a/1>")),
            ("identifier with quote", |_, r| has(r, Kind::Identifier, b"a'")),
            ("implication", |_, r| has(r, Kind::Operator, b"->")),
        ],
    },
    Concern {
        name: "numbers",
        prefix: "",
        fragments: &["0", "1", ".", "e", "E", "+", "-", "a"],
        limit: 7,
        pipe_operators: true,
        goals: &[
            ("float with exponent sign", |_, r| depth_of(r, Kind::Float) == 1 && r.tokens[0].end == 6),
            ("two floats", |_, r| depth_of(r, Kind::Float) == 2),
            ("exponent without digits", |s, r| s.starts_with(b"1.e") && r.tokens.len() == 2),
            ("ellipsis", |_, r| has(r, Kind::Operator, b"...")),
        ],
    },
    Concern {
        name: "integer limit",
        prefix: "922337203685477",
        fragments: &["0", "1", "5", "7", "8", "9"],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("largest integer", |_, r| r.tokens.first().is_some_and(|t| t.integer == i64::MAX)),
            ("one too large", |s, r| s == b"9223372036854775808" && r.outcome == Outcome::InvalidInteger(0)),
        ],
    },
    Concern {
        name: "float limit",
        prefix: "1.",
        fragments: &["0", "1", "2", "3", "7", "8", "9", "e", "-"],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("too large", |s, r| s.starts_with(b"1.e3") && matches!(r.outcome, Outcome::InvalidFloat(0))),
            ("too small", |s, r| s.starts_with(b"1.e-3") && matches!(r.outcome, Outcome::InvalidFloat(0))),
            ("largest power of ten", |s, r| s == b"1.e308" && r.outcome == Outcome::Complete),
        ],
    },
    Concern {
        name: "comments",
        prefix: "",
        fragments: &["/", "*", "#", "\n", "\r", "x", " "],
        limit: 7,
        pipe_operators: true,
        goals: &[
            ("comment then token", |s, r| s.starts_with(b"/**/") && has(r, Kind::Identifier, b"x")),
            ("several stars", |s, r| s.starts_with(b"/*x**/") && has(r, Kind::Identifier, b"x")),
            ("documented identifier", |_, r| r.tokens.first().is_some_and(|t| t.documentation.is_some())),
            ("unfinished comment", |s, r| s.starts_with(b"/*") && r.tokens.len() == 3),
            ("carriage return ends a line comment", |s, r| s.starts_with(b"#x\rx") && r.tokens.len() == 1),
        ],
    },
    Concern {
        name: "documentation",
        prefix: "",
        fragments: &["/** d */", "/* c */", "#l\n", " ", "x", ":", "{", "/**/", "\""],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("comment between doc comment and lambda", |_, r| r.tokens.first().is_some_and(|t| t.documentation.is_some() && t.begin > 15) && r.tokens.len() > 1),
            ("two documented tokens", |_, r| r.tokens.iter().filter(|t| t.documentation.is_some()).count() == 2),
            ("documented brace", |_, r| r.tokens.iter().any(|t| t.text == b"{" && t.documentation.is_some())),
        ],
    },
    Concern {
        name: "operators",
        prefix: "",
        fragments: &["<", ">", "|", "&", "=", "!", "-", "+", ".", "/"],
        limit: 5,
        pipe_operators: true,
        goals: &[
            ("pipe from", |_, r| has(r, Kind::Operator, b"<|")),
            ("pipe into", |_, r| has(r, Kind::Operator, b"|>")),
            ("maximal munch", |_, r| has(r, Kind::Operator, b"||") && has(r, Kind::Character, b">")),
        ],
    },
    Concern {
        name: "pipes disabled",
        prefix: "",
        fragments: &["<", "|", ">", "a", "\n", "\r", "é"],
        limit: 5,
        pipe_operators: false,
        goals: &[
            ("refused", |_, r| matches!(r.outcome, Outcome::PipeDisabled(_))),
            ("refused on a later line", |s, r| s.starts_with(b"\r\n\n") && matches!(r.outcome, Outcome::PipeDisabled(_))),
        ],
    },
    Concern {
        name: "keywords",
        prefix: "",
        fragments: &["i", "f", "in", "herit", "let", "rec", "or", "then", "else", "with", "assert", "'", "-", " "],
        limit: 4,
        pipe_operators: true,
        goals: &[
            ("inherit", |_, r| has(r, Kind::Keyword, b"inherit")),
            ("keyword prefix is an identifier", |_, r| has(r, Kind::Identifier, b"in-")),
            ("two keywords", |_, r| depth_of(r, Kind::Keyword) == 2),
        ],
    },
    Concern {
        name: "nesting",
        prefix: "",
        fragments: &["\"", "''", "${", "}", "{", "x", "/x", "/", " "],
        limit: 6,
        pipe_operators: true,
        goals: &[
            ("string in interpolation in string", |_, r| depth_of(r, Kind::Character) >= 3 && has_kind(r, Kind::InterpolationOpen) && has_kind(r, Kind::IndentedClose)),
            ("path in interpolation in path", |_, r| depth_of(r, Kind::Path) == 2 && has_kind(r, Kind::InterpolationOpen) && has(r, Kind::Character, b"}")),
            ("brace below the bottom", |s, _| s.starts_with(b"}}\"")),
        ],
    },
    Concern {
        name: "NUL in code",
        prefix: "",
        fragments: &["x", "\0", " ", "\"", "#", "/x", "''"],
        limit: 5,
        pipe_operators: true,
        goals: &[("NUL in a comment", |s, r| s.starts_with(b"#\0") && r.tokens.is_empty())],
    },
];

//VC: what remains after mutants/fixed.l, which repairs the escaped NUL and the locations at end of file
const DEVIATIONS_AFTER_FIX: &[Deviation] = &[
    Deviation::NulEndsInput,
    Deviation::EscapedLineBreakKept,
    Deviation::IndentedCarriageReturnKept,
    Deviation::SubnormalFloatRejected,
];

const ALL_DEVIATIONS: &[Deviation] = &[
    Deviation::EscapedNulAccepted,
    Deviation::NulEndsInput,
    Deviation::PathAtEndOfFileLocation,
    Deviation::EscapedLineBreakKept,
    Deviation::IndentedCarriageReturnKept,
    Deviation::SubnormalFloatRejected,
];

//VC: the concerns whose alphabet can express a deviation
fn concerns_showing(deviation: Deviation) -> &'static [&'static str] {
    match deviation {
        Deviation::EscapedNulAccepted => &["quoted lines", "indented lines"],
        Deviation::NulEndsInput => &["NUL in code"],
        Deviation::PathAtEndOfFileLocation => &["paths"],
        Deviation::EscapedLineBreakKept => &["quoted lines"],
        Deviation::IndentedCarriageReturnKept => &["indented lines"],
        Deviation::SubnormalFloatRejected => &["float limit"],
    }
}

//VC: run one concern and print either the coverage or the shortest counterexample; true if it passed
fn check(concern: &'static Concern, deviations: &'static [Deviation], audit: bool) -> bool {
    let start = Instant::now();
    let context = Context { concern, deviations };
    let mut checker =
        klaw::checker(SourceText { fragments: vec![], context }).cover("start", |s: &SourceText, _| s.fragments.is_empty());
    for (name, goal) in concern.goals {
        checker = checker.cover(name, move |s: &SourceText, _| {
            let source = s.source();
            goal(&source, &s.manual(&source))
        });
    }
    if audit {
        checker = checker.audit();
    }
    match checker.check() {
        Ok(covered) => {
            println!(
                "PASS  {:<16} distinct {:>8}  depth {}  goals {}/{}  {:.1}s",
                concern.name,
                covered.stats.distinct,
                covered.stats.depth,
                concern.goals.len(),
                concern.goals.len(),
                start.elapsed().as_secs_f32()
            );
            true
        }
        Err(klaw::Error::Violation(violation)) => {
            let source = violation.trace.replay().finish().source();
            println!("FAIL  {:<16} rule {}  shortest source {:?}", concern.name, violation.rule, String::from_utf8_lossy(&source));
            println!("      yylex:  {:?}", describe(&ffi::lex(&source, false, concern.pipe_operators)));
            let manual = Manual::lex(&source, deviations, concern.pipe_operators);
            let tokens: Vec<_> = joined_manual(&manual.tokens).iter().map(show).collect();
            println!("      oracle: {:?}", format!("{} | {:?} final {}", tokens.join(" "), manual.outcome, manual.final_offset));
            false
        }
        Err(other) => {
            println!("INCONCLUSIVE  {}  {other}", concern.name);
            false
        }
    }
}

fn show(token: &Joined) -> String {
    format!("{:?}({})@{}..{}", token.kind, token.text.escape_ascii(), token.begin, token.end)
}

fn describe(result: &ffi::LexResult) -> String {
    let tokens: Vec<_> = joined_real(&result.tokens).iter().map(show).collect();
    format!("{} | error {:?} {}:{} final {}", tokens.join(" "), result.error, result.error_line, result.error_column, result.final_offset)
}

fn main() {
    ffi::nix_init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let chosen = |concern: &&'static Concern| arguments.get(1).is_none_or(|name| concern.name == name);
    match arguments.first().map(String::as_str) {
        //VC: the shipped lexer with its known deviations written into the oracle: everything else must hold
        None | Some("known") => {
            let failures = CONCERNS.iter().filter(chosen).filter(|c| !check(c, ALL_DEVIATIONS, false)).count();
            std::process::exit(failures.min(1) as i32);
        }
        //VC: tolerate every known deviation but one, and print the shortest source that shows that one
        Some("strict") => {
            for deviation in ALL_DEVIATIONS {
                let others: Vec<_> = ALL_DEVIATIONS.iter().copied().filter(|d| d != deviation).collect();
                println!("-- without tolerating {deviation:?}");
                for concern in CONCERNS.iter().filter(|c| concerns_showing(*deviation).contains(&c.name)) {
                    check(concern, others.clone().leak(), false);
                }
            }
        }
        //VC: run with LD_PRELOAD=mutants/fixed.so: the repaired rules must now hold without tolerance
        Some("fixed") => {
            let failures = CONCERNS.iter().filter(chosen).filter(|c| !check(c, DEVIATIONS_AFTER_FIX, false)).count();
            std::process::exit(failures.min(1) as i32);
        }
        Some("count") => {
            for file in &arguments[1..] {
                let source = std::fs::read(file).unwrap();
                println!("{file}: {} bytes, {} tokens", source.len(), ffi::lex_count(&source, true));
            }
        }
        Some("position-table") => println!("{}", ffi::position_table_wrap()),
        //VC: check that the model itself is deterministic, on whichever concern is named
        Some("audit") => {
            for concern in CONCERNS.iter().filter(chosen) {
                check(concern, ALL_DEVIATIONS, true);
            }
        }
        Some("show") => println!("{}", describe(&ffi::lex(arguments[1].as_bytes(), false, true))),
        Some("evaluate") => println!("{:?}", ffi::evaluate(&arguments[1]).map_err(|e| e.to_string())),
        Some("time") => {
            for file in &arguments[1..] {
                let source = std::fs::read(file).unwrap();
                let nanoseconds = ffi::lex_benchmark(&source, 5, true);
                println!("{file}: {} bytes, {} tokens, {:.2} ns/byte", source.len(), ffi::lex_count(&source, true), nanoseconds / source.len() as f64);
            }
        }
        Some(other) => panic!("unknown mode {other}"),
    }
}
