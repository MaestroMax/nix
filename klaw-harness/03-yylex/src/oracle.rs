//VC: A hand-written lexer that follows the nix manual (doc/manual/source/language: string-literals.md, identifiers.md,
//VC: syntax.md, constructs/lookup-path.md). Where the manual has no grammar (path characters, float syntax) the
//VC: character classes at the top of lexer.l are used. It shares no code or tables with flex.

use crate::ffi::Kind;

//VC: places where the shipped lexer is known to differ from the rule; an empty list is the strict oracle
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Deviation {
    //VC: backslash NUL puts a NUL into a string value
    EscapedNulAccepted,
    //VC: a NUL between tokens is returned as token 0, which is end of input
    NulEndsInput,
    //VC: locations go back by one lexeme when a path is the last thing in the file
    PathAtEndOfFileLocation,
    //VC: backslash CR LF yields CR LF and not LF
    EscapedLineBreakKept,
    //VC: CR and CR LF are not translated inside indented strings, and only spaces are skipped after the opening
    IndentedCarriageReturnKept,
    //VC: floats that are finite and representable, but subnormal, are rejected
    SubnormalFloatRejected,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManualToken {
    pub kind: Kind,
    pub text: Vec<u8>,
    pub integer: i64,
    pub float_bits: u64,
    pub begin: usize,
    pub end: usize,
    pub documentation: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Complete,
    TrailingSlash(usize),
    //VC: start of the text piece and offset of the NUL; the error may point anywhere between
    NulInString(usize, usize),
    InvalidInteger(usize),
    InvalidFloat(usize),
    PipeDisabled(usize),
}

#[derive(Clone, Debug)]
pub struct ManualResult {
    pub tokens: Vec<ManualToken>,
    pub outcome: Outcome,
    pub final_offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Code { outermost: bool },
    Quoted,
    Indented,
    Path,
}

const KEYWORDS: [&str; 10] = ["if", "then", "else", "assert", "with", "let", "in", "rec", "inherit", "or"];
const OPERATORS: [&str; 12] = ["...", "==", "!=", "<=", ">=", "&&", "||", "->", "//", "++", "<|", "|>"];

//VC: PATH_CHAR in lexer.l
fn is_path_character(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"._-+".contains(&c)
}

//VC: length of the leading run of bytes for which `accept` holds
fn run(text: &[u8], accept: impl Fn(u8) -> bool) -> usize {
    text.iter().take_while(|c| accept(**c)).count()
}

//VC: length of `( "/" path_character+ )+ "/"?`, or 0
fn slash_segments(text: &[u8]) -> usize {
    let mut length = 0;
    loop {
        if text.get(length) != Some(&b'/') {
            return length;
        }
        let name = run(&text[length + 1..], is_path_character);
        if name == 0 {
            return if length == 0 { 0 } else { length + 1 };
        }
        length += 1 + name;
    }
}

//VC: candidates for a path literal: (munched length, text length, starts in the home directory)
fn path_candidate(text: &[u8]) -> Option<(usize, usize, bool)> {
    let home = text.first() == Some(&b'~');
    let head = if home { 1 } else { run(text, is_path_character) };
    let segments = slash_segments(&text[head..]);
    let literal = if segments > 0 { Some((head + segments, head + segments, home)) } else { None };
    let interpolated =
        if text[head..].starts_with(b"/${") { Some((head + 3, head + 1, home)) } else { None };
    literal.into_iter().chain(interpolated).max_by_key(|c| c.0)
}

//VC: string-literals.md: [A-Za-z][+\-.0-9A-Za-z]*:[!$%&'*+,\-./0-9:=?@A-Z_a-z~]+
fn uri_length(text: &[u8]) -> usize {
    if !text.first().is_some_and(|c| c.is_ascii_alphabetic()) {
        return 0;
    }
    let scheme = run(text, |c| c.is_ascii_alphanumeric() || b"+-.".contains(&c));
    if text.get(scheme) != Some(&b':') {
        return 0;
    }
    let rest = run(&text[scheme + 1..], |c| c.is_ascii_alphanumeric() || b"!$%&'*+,-./:=?@_~".contains(&c));
    if rest == 0 { 0 } else { scheme + 1 + rest }
}

//VC: constructs/lookup-path.md
fn lookup_path_length(text: &[u8]) -> usize {
    if text.first() != Some(&b'<') {
        return 0;
    }
    let mut length = 1;
    loop {
        let name = run(&text[length..], is_path_character);
        length += name;
        match (name, text.get(length)) {
            (0, _) => return 0,
            (_, Some(b'>')) => return length + 1,
            (_, Some(b'/')) => length += 1,
            _ => return 0,
        }
    }
}

//VC: FLOAT in lexer.l
fn float_length(text: &[u8]) -> usize {
    let digits = |from: usize| run(&text[from..], |c| c.is_ascii_digit());
    let whole = digits(0);
    let mantissa = match text.first() {
        Some(b'1'..=b'9') if text.get(whole) == Some(&b'.') => whole + 1 + digits(whole + 1),
        Some(b'0') if text.get(1) == Some(&b'.') && digits(2) > 0 => 2 + digits(2),
        Some(b'.') if digits(1) > 0 => 1 + digits(1),
        _ => return 0,
    };
    if matches!(text.get(mantissa), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(text.get(mantissa + 1), Some(b'+' | b'-')));
        let exponent = digits((mantissa + 1 + sign).min(text.len()));
        if exponent > 0 {
            return mantissa + 1 + sign + exponent;
        }
    }
    mantissa
}

//VC: length of a block comment that starts here, or 0 if it does not start or does not end
fn block_comment_length(text: &[u8]) -> usize {
    if !text.starts_with(b"/*") {
        return 0;
    }
    text[2..].windows(2).position(|pair| pair == b"*/").map_or(0, |found| found + 4)
}

pub struct Manual<'a> {
    source: &'a [u8],
    deviations: &'a [Deviation],
    pipe_operators: bool,
    position: usize,
    modes: Vec<Mode>,
    pending_documentation: Option<(usize, usize)>,
    tokens: Vec<ManualToken>,
}

impl<'a> Manual<'a> {
    pub fn lex(source: &'a [u8], deviations: &'a [Deviation], pipe_operators: bool) -> ManualResult {
        let mut lexer = Manual {
            source,
            deviations,
            pipe_operators,
            position: 0,
            modes: vec![Mode::Code { outermost: true }],
            pending_documentation: None,
            tokens: Vec::new(),
        };
        let outcome = loop {
            let step = match *lexer.modes.last().unwrap() {
                Mode::Code { outermost } => lexer.code(outermost),
                Mode::Quoted => lexer.quoted(),
                Mode::Indented => lexer.indented(),
                Mode::Path => lexer.path(),
            };
            if let Some(outcome) = step {
                break outcome;
            }
        };
        ManualResult { tokens: lexer.tokens, outcome, final_offset: lexer.position }
    }

    fn deviates(&self, deviation: Deviation) -> bool {
        self.deviations.contains(&deviation)
    }

    //VC: append a token covering `length` bytes and move past it
    fn emit(&mut self, kind: Kind, text: &[u8], length: usize) -> &mut ManualToken {
        let begin = self.position;
        self.position += length;
        self.tokens.push(ManualToken {
            kind,
            text: text.to_vec(),
            integer: 0,
            float_bits: 0,
            begin,
            end: self.position,
            documentation: self.pending_documentation.take(),
        });
        self.tokens.last_mut().unwrap()
    }

    fn code(&mut self, outermost: bool) -> Option<Outcome> {
        let text = &self.source[self.position..];
        let first = *match text.first() {
            Some(first) => first,
            None => return Some(Outcome::Complete),
        };

        let whitespace = run(text, |c| b" \t\r\n".contains(&c));
        if whitespace > 0 {
            self.position += whitespace;
            return None;
        }
        if first == b'#' {
            self.position += run(text, |c| c != b'\r' && c != b'\n');
            return None;
        }
        let comment = block_comment_length(text);
        if comment > 0 {
            //VC: a doc comment is /** followed by something other than another star or the closing slash
            if text.starts_with(b"/**") && !matches!(text.get(3), Some(b'/' | b'*')) && comment > 4 {
                self.pending_documentation = Some((self.position, self.position + comment));
            }
            self.position += comment;
            return None;
        }

        //VC: everything else is maximal munch
        let identifier = if first.is_ascii_alphabetic() || first == b'_' {
            run(text, |c| c.is_ascii_alphanumeric() || b"_'-".contains(&c))
        } else {
            0
        };
        let integer = run(text, |c| c.is_ascii_digit());
        let float = float_length(text);
        let uri = uri_length(text);
        let lookup = lookup_path_length(text);
        let path = path_candidate(text);
        let operator = OPERATORS.iter().find(|o| text.starts_with(o.as_bytes())).copied();
        let longest = [identifier, integer, float, uri, lookup, path.map_or(0, |p| p.0), operator.map_or(0, str::len)]
            .into_iter()
            .max()
            .unwrap();

        if longest == 0 || (longest == 1 && operator.is_none() && identifier + integer == 0) {
            return self.punctuation(first, outermost);
        }
        if longest == identifier {
            let name = &text[..identifier];
            let keyword = KEYWORDS.iter().any(|k| k.as_bytes() == name);
            self.emit(if keyword { Kind::Keyword } else { Kind::Identifier }, name, identifier);
        } else if longest == integer {
            let digits = std::str::from_utf8(&text[..integer]).unwrap();
            match digits.parse::<i64>() {
                Ok(value) => self.emit(Kind::Integer, b"", integer).integer = value,
                Err(_) => return Some(Outcome::InvalidInteger(self.position)),
            }
        } else if longest == float {
            let literal = std::str::from_utf8(&text[..float]).unwrap();
            let value: f64 = literal.parse().unwrap();
            let mantissa_is_zero = !literal.split(['e', 'E']).next().unwrap().bytes().any(|c| (b'1'..=b'9').contains(&c));
            let underflow = !mantissa_is_zero && value == 0.0;
            let subnormal = value.is_subnormal() && self.deviates(Deviation::SubnormalFloatRejected);
            if value.is_infinite() || underflow || subnormal {
                return Some(Outcome::InvalidFloat(self.position));
            }
            self.emit(Kind::Float, b"", float).float_bits = value.to_bits();
        } else if longest == uri {
            self.emit(Kind::Uri, &text[..uri], uri);
        } else if longest == lookup {
            self.emit(Kind::LookupPath, &text[..lookup], lookup);
        } else if operator.is_some_and(|o| o.len() == longest) {
            let spelling = operator.unwrap();
            if !self.pipe_operators && (spelling == "<|" || spelling == "|>") {
                return Some(Outcome::PipeDisabled(self.position));
            }
            self.emit(Kind::Operator, spelling.as_bytes(), longest);
        } else {
            let (_, length, home) = path.unwrap();
            self.emit(if home { Kind::HomePath } else { Kind::Path }, &text[..length], length);
            self.modes.push(Mode::Path);
        }
        None
    }

    fn punctuation(&mut self, first: u8, outermost: bool) -> Option<Outcome> {
        let text = &self.source[self.position..];
        if text.starts_with(b"${") {
            self.emit(Kind::InterpolationOpen, b"", 2);
            self.modes.push(Mode::Code { outermost: false });
        } else if text.starts_with(b"''") {
            //VC: whitespace up to and including the first newline is not part of the string
            let spaces_only = self.deviates(Deviation::IndentedCarriageReturnKept);
            let blank = run(&text[2..], |c| c == b' ' || (!spaces_only && c == b'\t'));
            let line_break = match &text[2 + blank..] {
                [b'\n', ..] => 1,
                [b'\r', b'\n', ..] if !spaces_only => 2,
                [b'\r', ..] if !spaces_only => 1,
                _ => 0,
            };
            self.emit(Kind::IndentedOpen, b"", if line_break > 0 { 2 + blank + line_break } else { 2 });
            self.modes.push(Mode::Indented);
        } else if first == 0 && self.deviates(Deviation::NulEndsInput) {
            self.position += 1;
            return Some(Outcome::Complete);
        } else {
            self.emit(Kind::Character, &[first], 1);
            match first {
                b'"' => self.modes.push(Mode::Quoted),
                b'{' => self.modes.push(Mode::Code { outermost: false }),
                b'}' if !outermost => {
                    self.modes.pop();
                }
                _ => {}
            }
        }
        None
    }

    //VC: string_char in string-literals.md, plus the prose rule that $${ is literal
    fn quoted(&mut self) -> Option<Outcome> {
        let text = &self.source[self.position..];
        match text {
            [] => return Some(Outcome::Complete),
            [b'"', ..] => {
                self.emit(Kind::Character, b"\"", 1);
                self.modes.pop();
            }
            [b'$', b'{', ..] => {
                self.emit(Kind::InterpolationOpen, b"", 2);
                self.modes.push(Mode::Code { outermost: false });
            }
            [b'$', b'$', ..] => {
                self.emit(Kind::Text, b"$$", 2);
            }
            //VC: an unfinished string; the grammar reports it
            [b'$'] | [b'\\'] | [b'$', b'\\'] => {
                self.position = self.source.len();
                return Some(Outcome::Complete);
            }
            [b'\\', b'\r', b'\n', ..] if !self.deviates(Deviation::EscapedLineBreakKept) => {
                self.emit(Kind::Text, b"\n", 3);
            }
            [b'\\', b'\r', ..] if !self.deviates(Deviation::EscapedLineBreakKept) => {
                self.emit(Kind::Text, b"\n", 2);
            }
            [b'\\', escaped, ..] => return self.escape(Kind::Text, *escaped, 2),
            [b'\r', b'\n', ..] => {
                self.emit(Kind::Text, b"\n", 2);
            }
            [b'\r', ..] => {
                self.emit(Kind::Text, b"\n", 1);
            }
            [0, ..] => return Some(self.nul(self.position)),
            [other, ..] => {
                self.emit(Kind::Text, &[*other], 1);
            }
        }
        None
    }

    //VC: \n \r \t, and any other character stands for itself; the character is the last of `length` bytes
    fn escape(&mut self, kind: Kind, escaped: u8, length: usize) -> Option<Outcome> {
        let value = match escaped {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            0 if !self.deviates(Deviation::EscapedNulAccepted) => return Some(self.nul(self.position + length - 1)),
            other => other,
        };
        self.emit(kind, &[value], length);
        None
    }

    //VC: strings cannot contain NUL; the text piece starts after the last token that is not text
    fn nul(&self, offset: usize) -> Outcome {
        let start = self
            .tokens
            .iter()
            .rev()
            .find(|t| !matches!(t.kind, Kind::Text | Kind::IndentedText))
            .map_or(0, |t| t.end);
        Outcome::NulInString(start, offset)
    }

    //VC: indented_string_char in string-literals.md
    fn indented(&mut self) -> Option<Outcome> {
        let text = &self.source[self.position..];
        let translate = !self.deviates(Deviation::IndentedCarriageReturnKept);
        match text {
            [] => return Some(Outcome::Complete),
            [b'\'', b'\'', b'$', ..] => {
                self.emit(Kind::IndentedText, b"$", 3);
            }
            [b'\'', b'\'', b'\'', ..] => {
                self.emit(Kind::IndentedText, b"''", 3);
            }
            [b'\'', b'\'', b'\\', escaped, ..] => return self.escape(Kind::IndentedText, *escaped, 4),
            [b'\'', b'\'', ..] => {
                self.emit(Kind::IndentedClose, b"", 2);
                self.modes.pop();
            }
            [b'$', b'{', ..] => {
                self.emit(Kind::InterpolationOpen, b"", 2);
                self.modes.push(Mode::Code { outermost: false });
            }
            [b'$', b'$', ..] => {
                self.emit(Kind::IndentedText, b"$$", 2);
            }
            [b'\r', b'\n', ..] if translate => {
                self.emit(Kind::IndentedText, b"\n", 2);
            }
            [b'\r', ..] if translate => {
                self.emit(Kind::IndentedText, b"\n", 1);
            }
            [0, ..] => return Some(self.nul(self.position)),
            [other, ..] => {
                self.emit(Kind::IndentedText, &[*other], 1);
            }
        }
        None
    }

    //VC: the rest of a path after its first lexeme or after an interpolation
    fn path(&mut self) -> Option<Outcome> {
        let text = &self.source[self.position..];
        let more = run(text, |c| is_path_character(c) || c == b'/');
        if more > 0 {
            self.emit(Kind::Text, &text[..more], more);
            return None;
        }
        if text.starts_with(b"${") {
            self.emit(Kind::InterpolationOpen, b"", 2);
            self.modes.push(Mode::Code { outermost: false });
            return None;
        }
        if self.tokens.last().is_some_and(|t| t.kind != Kind::Character && t.text.last() == Some(&b'/')) {
            return Some(Outcome::TrailingSlash(self.position));
        }
        self.emit(Kind::PathEnd, b"", 0);
        self.modes.pop();
        None
    }
}

//VC: line and column of an offset; lines end with LF, CR LF or a lone CR (comment in libutil/position.cc)
pub fn line_and_column(source: &[u8], offset: usize) -> (u32, u32) {
    let mut line = 1;
    let mut start = 0;
    let mut index = 0;
    while index < source.len() {
        let length = match &source[index..] {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        };
        if length > 0 && index + length <= offset {
            line += 1;
            start = index + length;
        }
        index += length.max(1);
    }
    (line, (offset - start) as u32 + 1)
}
