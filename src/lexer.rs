//! The lexer: splits source text into tokens as Part 1 of the reference describes.

use crate::diag::{Diagnostic, Span};
use crate::token::{FPart, Hole, Kw, P, Tok, Token};

/// The tokens of a file and the warnings found while reading them.
#[derive(Debug, Clone)]
pub struct Lexed {
    /// The text the spans refer to: the source with CRLF read as LF and without a BOM.
    pub text: String,
    pub tokens: Vec<Token>,
    pub warnings: Vec<Diagnostic>,
}

const ESCAPES_HELP: &str = r#"the escapes are \n \r \t \\ \" \' \0 and \u{H}"#;

/// Bidirectional control characters (1.1).
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Reads CRLF as LF and drops a BOM (1.1). Spans of later errors refer to the result.
fn normalize(source: &str) -> Result<String, Diagnostic> {
    let source = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    for (i, c) in source.char_indices() {
        if is_bidi_control(c) {
            return Err(Diagnostic::error(
                Span::new(i, i + c.len_utf8()),
                "bidirectional control character in source",
            )
            .with_help("in a string, write it as `\\u{...}`"));
        }
    }
    let bytes = source.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            return Err(
                Diagnostic::error(Span::new(i, i + 1), "a CR that is not followed by LF")
                    .with_help("end lines with LF or CRLF"),
            );
        }
    }
    Ok(source.replace("\r\n", "\n"))
}

/// Splits a source file into tokens.
pub fn lex(source: &str) -> Result<Lexed, Diagnostic> {
    let text = normalize(source)?;
    let mut lx = Lexer::new(&text, 0);
    lx.run()?;
    let tokens = lx.tokens;
    let warnings = lx.warnings;
    Ok(Lexed {
        text,
        tokens,
        warnings,
    })
}

struct Lexer<'a> {
    src: &'a str,
    /// Offset of `src` in the file, for the spans of a hole's tokens.
    base: usize,
    pos: usize,
    tokens: Vec<Token>,
    warnings: Vec<Diagnostic>,
    glued: bool,
    newline: bool,
    /// The line and marker of the last one-line `##` or `###` comment that filled its line.
    last_marker_comment: Option<(usize, &'static str)>,
    /// Inside a hole: comments and literals are not read.
    in_hole: bool,
    /// The offset where each line starts.
    line_starts: Vec<usize>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, base: usize) -> Lexer<'a> {
        Lexer {
            src,
            base,
            pos: 0,
            tokens: Vec::new(),
            warnings: Vec::new(),
            glued: false,
            newline: true,
            last_marker_comment: None,
            in_hole: false,
            line_starts: std::iter::once(0)
                .chain(src.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
        }
    }

    fn span(&self, lo: usize, hi: usize) -> Span {
        Span::new(self.base + lo, self.base + hi)
    }

    fn err(&self, lo: usize, hi: usize, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::error(self.span(lo, hi), msg)
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// The 0-based line of an offset.
    fn line_number(&self, at: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= at) - 1
    }

    fn line_bounds(&self, at: usize) -> (usize, usize) {
        let line = self.line_number(at);
        let start = self.line_starts[line];
        let end = self
            .line_starts
            .get(line + 1)
            .map_or(self.src.len(), |next| next - 1);
        (start, end)
    }

    fn push(&mut self, tok: Tok, lo: usize) {
        let span = self.span(lo, self.pos);
        self.tokens.push(Token {
            tok,
            span,
            glued: self.glued,
            newline_before: self.newline,
        });
        self.glued = true;
        self.newline = false;
    }

    fn prev_is_dot(&self) -> bool {
        matches!(self.tokens.last(), Some(t) if t.tok.is(P::Dot))
    }

    fn run(&mut self) -> Result<(), Diagnostic> {
        while let Some(c) = self.peek() {
            let lo = self.pos;
            match c {
                ' ' | '\t' => {
                    self.bump();
                    self.glued = false;
                }
                '\n' => {
                    self.bump();
                    self.glued = false;
                    self.newline = true;
                }
                '#' if !self.in_hole => self.comment()?,
                '0'..='9' => self.number()?,
                '"' if !self.in_hole => {
                    let s = self.string()?;
                    self.push(Tok::Str(s), lo);
                }
                '`' if !self.in_hole => self.raw_string()?,
                '\'' if !self.in_hole => self.char_literal()?,
                c if is_ident_start(c) => self.ident()?,
                c => {
                    if let Some(p) = P::BY_LENGTH
                        .into_iter()
                        .find(|p| self.rest().starts_with(p.as_str()))
                    {
                        self.pos += p.as_str().len();
                        self.push(Tok::P(p), lo);
                    } else if c.is_alphabetic() {
                        return Err(self
                            .err(
                                lo,
                                lo + c.len_utf8(),
                                format!("`{c}` cannot be part of a name"),
                            )
                            .with_help("names use the ASCII letters, digits and `_`"));
                    } else {
                        return Err(self.err(
                            lo,
                            lo + c.len_utf8(),
                            format!("unexpected character `{c}`"),
                        ));
                    }
                }
            }
        }
        let end = self.pos;
        self.push(Tok::Eof, end);
        Ok(())
    }

    // ---- comments (1.2) ----

    fn comment(&mut self) -> Result<(), Diagnostic> {
        let lo = self.pos;
        let (line_start, line_end) = self.line_bounds(lo);
        let at_line_start = self.src[line_start..lo]
            .chars()
            .all(|c| c == ' ' || c == '\t');
        let line_rest = &self.src[lo..line_end];
        let trimmed = line_rest.trim_end_matches([' ', '\t']);
        let line_no = self.line_number(lo);

        if at_line_start && (trimmed == "##" || trimmed == "###") {
            let marker: &'static str = if trimmed == "##" { "##" } else { "###" };
            let continues = matches!(self.last_marker_comment,
                Some((l, m)) if l + 1 == line_no && m == marker);
            if continues {
                // A bare marker right after a one-line comment continues it.
                self.last_marker_comment = Some((line_no, marker));
                self.pos = line_end;
                self.glued = false;
                return Ok(());
            }
            // A block comment or a doc block: skip to the closing marker line.
            let mut at = line_end;
            loop {
                if at >= self.src.len() {
                    let what = if marker == "##" {
                        "block comment"
                    } else {
                        "doc block"
                    };
                    return Err(self
                        .err(lo, line_end, format!("this {what} is not closed"))
                        .with_help(format!("close it with a line that holds only `{marker}`")));
                }
                let start = at + 1;
                let end = self.src[start..]
                    .find('\n')
                    .map_or(self.src.len(), |i| start + i);
                if self.src[start..end].trim_matches([' ', '\t']) == marker {
                    self.pos = end;
                    break;
                }
                at = end;
            }
            self.last_marker_comment = None;
            self.glued = false;
            return Ok(());
        }

        // A line comment.
        if at_line_start {
            let marker = if line_rest.starts_with("####") {
                None
            } else if line_rest.starts_with("###") {
                Some("###")
            } else if line_rest.starts_with("##") {
                Some("##")
            } else {
                None
            };
            self.last_marker_comment = marker.map(|m| (line_no, m));
        } else {
            self.last_marker_comment = None;
        }
        self.special_comment(lo, line_rest, at_line_start, line_no)?;
        self.pos = line_end;
        self.glued = false;
        Ok(())
    }

    fn special_comment(
        &mut self,
        lo: usize,
        text: &str,
        at_line_start: bool,
        line_no: usize,
    ) -> Result<(), Diagnostic> {
        let span_hi = lo + text.len();
        if let Some(rest) = text.strip_prefix("# ofan edition") {
            let well_formed = rest.strip_prefix(" = ").is_some_and(|y| {
                y.trim_end().len() == 4 && y.trim_end().bytes().all(|b| b.is_ascii_digit())
            });
            if !well_formed {
                return Err(self
                    .err(lo, span_hi, "this edition line is not well formed")
                    .with_help("`# ofan edition = 2027`"));
            }
            let first_is_shebang = self.src.starts_with("#!");
            let allowed_line = if first_is_shebang { 1 } else { 0 };
            if line_no != allowed_line || !at_line_start {
                return Err(self
                    .err(
                        lo,
                        span_hi,
                        "the edition line goes on the first line of the file",
                    )
                    .with_help("or on the second line, after a `#!` line"));
            }
            return Ok(());
        }
        if text.starts_with("#[") || text.starts_with("#![") {
            self.warnings.push(
                Diagnostic::warning(
                    self.span(lo, span_hi),
                    "this line is a comment in Ofan; attributes are written `@name`, and derivation is the statement `derive Debug on T;`",
                )
                .with_help("write `@name` for an attribute, or `# [` to keep a comment"),
            );
            return Ok(());
        }
        if at_line_start {
            let after = &text[1..];
            let directive = after.starts_with("include <")
                || after.starts_with("include \"")
                || ["define ", "undef ", "ifdef ", "ifndef "].iter().any(|d| {
                    after
                        .strip_prefix(d)
                        .is_some_and(|r| r.starts_with(is_ident_start))
                })
                || after.starts_with("endif")
                || after.starts_with("pragma ")
                || after.starts_with("if 0")
                || after.starts_with("if 1")
                || after.starts_with("if defined");
            if directive {
                self.warnings.push(
                    Diagnostic::warning(
                        self.span(lo, span_hi),
                        "this line is a comment in Ofan; C directives do not exist",
                    )
                    .with_help("`use` imports a module; integer types are built in (`u32`); write `# include` to keep this as a comment"),
                );
            }
        }
        Ok(())
    }

    // ---- names and reserved words (1.4, 1.5) ----

    fn ident(&mut self) -> Result<(), Diagnostic> {
        let lo = self.pos;
        while self.peek().is_some_and(is_ident_char) {
            self.bump();
        }
        let word = &self.src[lo..self.pos];
        if !self.in_hole && self.peek() == Some('"') {
            if word == "f" {
                return self.format_literal(lo);
            }
            if word == "r" {
                let raw = self.src[self.pos + 1..]
                    .find(['"', '\n'])
                    .map_or("", |i| &self.src[self.pos + 1..self.pos + 1 + i]);
                return Err(self
                    .err(
                        lo,
                        self.pos + 1,
                        "raw strings are written between backticks",
                    )
                    .with_help(format!("write `` `{raw}` ``")));
            }
        }
        if let Some(c) = self.peek().filter(|c| !c.is_ascii() && c.is_alphabetic()) {
            let at = self.pos;
            return Err(self
                .err(
                    at,
                    at + c.len_utf8(),
                    format!("`{c}` cannot be part of a name"),
                )
                .with_help("names use the ASCII letters, digits and `_`"));
        }
        let tok = if word == "_" {
            Tok::Underscore
        } else if let Some(k) = Kw::from_word(word) {
            Tok::Kw(k)
        } else {
            Tok::Ident(word.to_string())
        };
        self.push(tok, lo);
        Ok(())
    }

    // ---- numbers (1.7) ----

    /// Reads digits of a radix, with `_` only between two digits.
    fn digits(&mut self, radix: u32, lo: usize) -> Result<String, Diagnostic> {
        let mut out = String::new();
        let mut prev_digit = false;
        while let Some(c) = self.peek() {
            if c.is_digit(radix) {
                out.push(c);
                prev_digit = true;
                self.bump();
            } else if c == '_' {
                let next_digit = self.peek_at(1).is_some_and(|n| n.is_digit(radix));
                if !prev_digit || !next_digit {
                    let at = self.pos;
                    let end = self.word_end(at);
                    return Err(self
                        .err(lo.min(at), end, "`_` may stand only between two digits")
                        .with_help(format!("`{}`", self.src[lo..end].replace('_', ""))));
                }
                prev_digit = false;
                self.bump();
            } else {
                break;
            }
        }
        Ok(out)
    }

    fn word_end(&self, from: usize) -> usize {
        self.src[from..]
            .find(|c: char| !is_ident_char(c))
            .map_or(self.src.len(), |i| from + i)
    }

    fn suffix_error(&self, lo: usize) -> Diagnostic {
        let end = self.word_end(self.pos);
        let text = &self.src[lo..end];
        let number = &self.src[lo..self.pos];
        let letter = self.peek().unwrap_or('_');
        Diagnostic::error(
            self.span(lo, end),
            format!(
                "`{text}` is a number directly followed by `{letter}`; Ofan has no literal suffixes"
            ),
        )
        .with_help(format!(
            "write the type on the variable instead, or `{number} {}` if these are two tokens",
            &self.src[self.pos..end]
        ))
    }

    fn number(&mut self) -> Result<(), Diagnostic> {
        let lo = self.pos;
        // After a `.` that accesses a field, digits are an index (1.7).
        if self.prev_is_dot() && self.glued {
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.bump();
            }
            let text = self.src[lo..self.pos].to_string();
            let value = text.parse().ok();
            self.push(Tok::Int { text, value }, lo);
            return Ok(());
        }
        let first = self.peek().unwrap();
        let second = self.peek_at(1);
        if first == '0' {
            match second {
                Some('x') | Some('b') => {
                    let radix = if second == Some('x') { 16 } else { 2 };
                    self.pos += 2;
                    if self.peek() == Some('_') {
                        let end = self.word_end(self.pos);
                        return Err(self.err(lo, end, "`_` may stand only between two digits"));
                    }
                    let digits = self.digits(radix, lo)?;
                    if digits.is_empty() {
                        return Err(self.err(
                            lo,
                            self.pos,
                            format!("`{}` has no digits", &self.src[lo..self.pos]),
                        ));
                    }
                    if self.peek().is_some_and(is_ident_char) {
                        return Err(self.suffix_error(lo));
                    }
                    let text = self.src[lo..self.pos].to_string();
                    let value = u128::from_str_radix(&digits, radix).ok();
                    self.push(Tok::Int { text, value }, lo);
                    return Ok(());
                }
                Some('X') | Some('B') => {
                    let p = second.unwrap();
                    let end = self.word_end(lo);
                    return Err(self
                        .err(lo, end, format!("`0{p}` is not a valid prefix"))
                        .with_help(format!("use `0{}`", p.to_ascii_lowercase())));
                }
                Some('o') | Some('O') => {
                    let end = self.word_end(lo);
                    return Err(self
                        .err(lo, end, "octal literals do not exist")
                        .with_help("use `0x` or decimal"));
                }
                _ => {}
            }
        }
        let int_digits = self.digits(10, lo)?;
        let mut is_float = false;
        if self.peek() == Some('.') {
            match self.peek_at(1) {
                Some(c) if c.is_ascii_digit() => {
                    self.bump();
                    self.digits(10, lo)?;
                    is_float = true;
                }
                Some('.') => {}
                Some(c) if is_ident_start(c) => {}
                _ => {
                    let text = &self.src[lo..self.pos];
                    return Err(self
                        .err(
                            lo,
                            self.pos + 1,
                            format!("`{text}.` is not a float literal"),
                        )
                        .with_help(format!("`{text}.0`")));
                }
            }
        }
        let exp_follows = |lx: &Lexer, at: usize| -> bool {
            match lx.peek_at(at) {
                Some(c) if c.is_ascii_digit() => true,
                Some('+') | Some('-') => lx.peek_at(at + 1).is_some_and(|c| c.is_ascii_digit()),
                _ => false,
            }
        };
        match self.peek() {
            Some('e') if exp_follows(self, 1) => {
                if !is_float {
                    let end = self.exponent_end(self.pos);
                    let text = &self.src[lo..end];
                    let mantissa = &self.src[lo..self.pos];
                    return Err(self
                        .err(
                            lo,
                            end,
                            format!("`{text}` is neither a float nor an integer literal"),
                        )
                        .with_help(format!(
                            "`{mantissa}.0{}` for a float, or `{}` for an integer",
                            &self.src[self.pos..end],
                            integer_spelling(text).unwrap_or_else(|| "an integer".into())
                        )));
                }
                self.bump();
                if matches!(self.peek(), Some('+') | Some('-')) {
                    self.bump();
                }
                self.digits(10, lo)?;
            }
            Some('E') if exp_follows(self, 1) => {
                let end = self.exponent_end(self.pos);
                let text = &self.src[lo..end];
                return Err(self
                    .err(
                        lo,
                        end,
                        format!("`{text}`: the exponent is written with `e`"),
                    )
                    .with_help(format!("`{}`", text.replace('E', "e"))));
            }
            _ => {}
        }
        if self.peek().is_some_and(is_ident_char) {
            return Err(self.suffix_error(lo));
        }
        let text = self.src[lo..self.pos].to_string();
        if is_float {
            let value = text
                .replace('_', "")
                .parse::<f64>()
                .unwrap_or(f64::INFINITY);
            self.push(Tok::Float { text, value }, lo);
        } else {
            let value = int_digits.parse::<u128>().ok();
            self.push(Tok::Int { text, value }, lo);
        }
        Ok(())
    }

    fn exponent_end(&self, from: usize) -> usize {
        let mut end = from + 1;
        let bytes = self.src.as_bytes();
        if matches!(bytes.get(end), Some(b'+') | Some(b'-')) {
            end += 1;
        }
        while bytes
            .get(end)
            .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
        {
            end += 1;
        }
        end
    }

    // ---- strings and characters (1.8) ----

    /// Reads an escape after its `\`.
    fn escape(&mut self, backslash: usize) -> Result<char, Diagnostic> {
        let Some(c) = self.bump() else {
            return Err(self
                .err(backslash, self.pos, "invalid escape `\\`")
                .with_help(ESCAPES_HELP));
        };
        Ok(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            '0' => '\0',
            'u' => {
                if self.peek() != Some('{') {
                    return Err(self
                        .err(
                            backslash,
                            self.pos,
                            "`\\u` is written `\\u{H}`, with one to six hexadecimal digits",
                        )
                        .with_help(ESCAPES_HELP));
                }
                self.bump();
                let start = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                    self.bump();
                }
                let digits = &self.src[start..self.pos];
                if self.peek() != Some('}') || digits.is_empty() || digits.len() > 6 {
                    let end = self.src[self.pos..]
                        .find('}')
                        .map_or(self.pos, |i| self.pos + i + 1);
                    return Err(self.err(
                        backslash,
                        end,
                        "`\\u{...}` takes one to six hexadecimal digits",
                    ));
                }
                self.bump();
                let value = u32::from_str_radix(digits, 16).unwrap();
                match char::from_u32(value) {
                    Some(c) => c,
                    None => {
                        return Err(self
                            .err(
                                backslash,
                                self.pos,
                                format!("`\\u{{{digits}}}` is not a Unicode scalar value"),
                            )
                            .with_help("valid values are 0 to 10FFFF, excluding D800 to DFFF"));
                    }
                }
            }
            '\n' => {
                return Err(self
                    .err(
                        backslash,
                        self.pos,
                        "invalid escape `\\` at the end of a line",
                    )
                    .with_help(ESCAPES_HELP));
            }
            other => {
                return Err(self
                    .err(backslash, self.pos, format!("invalid escape `\\{other}`"))
                    .with_help(ESCAPES_HELP));
            }
        })
    }

    fn string(&mut self) -> Result<String, Diagnostic> {
        let lo = self.pos;
        self.bump();
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => {
                    return Err(self
                        .err(
                            lo,
                            self.pos,
                            "a string literal ends on the line where it starts",
                        )
                        .with_help(
                            "write `\\n` for a line break, or use a raw string between backticks",
                        ));
                }
                Some('"') => {
                    self.bump();
                    return Ok(out);
                }
                Some('\\') => {
                    let at = self.pos;
                    self.bump();
                    out.push(self.escape(at)?);
                }
                Some(c) => {
                    self.bump();
                    out.push(c);
                }
            }
        }
    }

    fn raw_string(&mut self) -> Result<(), Diagnostic> {
        let lo = self.pos;
        self.bump();
        let Some(len) = self.rest().find('`') else {
            return Err(self
                .err(lo, lo + 1, "this raw string is not closed")
                .with_help("end it with a backtick"));
        };
        let body = self.rest()[..len].to_string();
        self.pos += len + 1;
        if self.peek().is_some_and(|c| is_ident_char(c) || c == '`') {
            return Err(self.err(lo, self.pos, "a backtick cannot appear inside a raw string"));
        }
        self.push(Tok::RawStr(body), lo);
        Ok(())
    }

    fn char_literal(&mut self) -> Result<(), Diagnostic> {
        let lo = self.pos;
        self.bump();
        let c = match self.peek() {
            None => return Err(self.err(lo, self.pos, "this `char` literal is not closed")),
            Some('\n') => {
                return Err(self
                    .err(lo, self.pos + 1, "a line break inside a `char` literal")
                    .with_help("write `'\\n'`"));
            }
            Some('\'') => {
                self.bump();
                return Err(self.err(lo, self.pos, "a `char` literal holds exactly one character"));
            }
            Some('\\') => {
                let at = self.pos;
                self.bump();
                self.escape(at)?
            }
            Some(c) => {
                self.bump();
                c
            }
        };
        if self.peek() == Some('\'') {
            self.bump();
            self.push(Tok::Char(c), lo);
            return Ok(());
        }
        if is_ident_start(c) {
            let end = self.word_end(self.pos);
            if self.src[end..].starts_with('\'') {
                return Err(self.err(lo, end + 1, "a `char` literal holds exactly one character"));
            }
            let name = &self.src[lo..end];
            return Err(self
                .err(
                    lo,
                    end,
                    format!("a lifetime `{name}` is not valid; regions are named without a quote"),
                )
                .with_help("`<r1>` with `&r1 T`"));
        }
        let (_, line_end) = self.line_bounds(self.pos);
        if let Some(i) = self.src[self.pos..line_end].find('\'') {
            return Err(self.err(
                lo,
                self.pos + i + 1,
                "a `char` literal holds exactly one character",
            ));
        }
        Err(self.err(lo, self.pos, "this `char` literal is not closed"))
    }

    // ---- format literals (1.8, 5.11) ----

    fn format_literal(&mut self, lo: usize) -> Result<(), Diagnostic> {
        self.bump(); // the quote
        let mut parts = Vec::new();
        let mut text = String::new();
        let unclosed = |lx: &Lexer, at: usize| {
            lx.err(lo, at, "a format literal ends on the line where it starts")
                .with_help("write `\\n` for a line break")
        };
        loop {
            match self.peek() {
                None | Some('\n') => return Err(unclosed(self, self.pos)),
                Some('"') => {
                    self.bump();
                    break;
                }
                Some('\\') => {
                    let at = self.pos;
                    self.bump();
                    text.push(self.escape(at)?);
                }
                Some('{') if self.peek_at(1) == Some('{') => {
                    self.pos += 2;
                    text.push('{');
                }
                Some('}') if self.peek_at(1) == Some('}') => {
                    self.pos += 2;
                    text.push('}');
                }
                Some('}') => {
                    let at = self.pos;
                    return Err(self
                        .err(at, at + 1, "a `}` in a format literal is written `}}`")
                        .with_help("`{{` and `}}` write braces"));
                }
                Some('{') => {
                    if !text.is_empty() {
                        parts.push(FPart::Text(std::mem::take(&mut text)));
                    }
                    parts.push(FPart::Hole(self.hole(lo)?));
                }
                Some(c) => {
                    self.bump();
                    text.push(c);
                }
            }
        }
        if !text.is_empty() {
            parts.push(FPart::Text(text));
        }
        self.push(Tok::FStr(parts), lo);
        Ok(())
    }

    fn hole(&mut self, literal_lo: usize) -> Result<Hole, Diagnostic> {
        let open = self.pos;
        self.bump();
        let expr_lo = self.pos;
        let mut depth: i32 = 0;
        let expr_hi;
        loop {
            match self.peek() {
                None | Some('\n') => {
                    return Err(self
                        .err(
                            literal_lo,
                            self.pos,
                            "a format literal ends on the line where it starts",
                        )
                        .with_help("write `\\n` for a line break"));
                }
                Some('"') => {
                    return Err(self
                        .err(open, self.pos + 1, "a hole holds no string")
                        .with_help("put it in a `let` before the literal"));
                }
                Some('{') => {
                    let at = self.pos;
                    return Err(self
                        .err(at, at + 1, "a hole holds no `{`")
                        .with_help("put the value in a `let` before the literal"));
                }
                Some('\'') => {
                    let at = self.pos;
                    return Err(self
                        .err(at, at + 1, "a hole holds no `char` literal")
                        .with_help("put the value in a `let` before the literal"));
                }
                Some('\\') => {
                    let at = self.pos;
                    return Err(self
                        .err(at, at + 2, "a hole holds no escape")
                        .with_help("put the value in a `let` before the literal"));
                }
                Some('(') | Some('[') => {
                    depth += 1;
                    self.bump();
                }
                Some(')') | Some(']') => {
                    depth -= 1;
                    self.bump();
                }
                Some(':') if depth > 0 => {
                    let at = self.pos;
                    let mut d = self.err(at, at + 1, "a `:` inside the `( )` or `[ ]` of a hole");
                    let inner = &self.src[expr_lo..at];
                    if let Some(b) = inner.rfind('[') {
                        let after = &self.src[at + 1..];
                        let end = after.find(']').unwrap_or(after.len());
                        d = d.with_help(format!(
                            "`{}[{}..{}]`",
                            &inner[..b],
                            &inner[b + 1..],
                            &after[..end]
                        ));
                    }
                    return Err(d);
                }
                Some(':') | Some('}') => {
                    expr_hi = self.pos;
                    break;
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
        let expr_text = &self.src[expr_lo..expr_hi];
        let lead = expr_text.starts_with([' ', '\t']);
        let trail = expr_text.ends_with([' ', '\t']);
        if lead || trail {
            let inner = expr_text.trim_matches([' ', '\t']);
            let msg = match (lead, trail) {
                (true, true) => "whitespace before or after the expression in a hole",
                (true, false) => "whitespace before the expression of a hole",
                _ => "whitespace after the expression of a hole",
            };
            let close = self.src[expr_hi..]
                .find('}')
                .map_or(expr_hi, |i| expr_hi + i);
            let options = &self.src[expr_hi..close];
            return Err(self
                .err(open, close + 1, msg)
                .with_help(format!("write `{{{inner}{options}}}`")));
        }
        if expr_text.is_empty() {
            return Err(self
                .err(open, expr_hi + 1, "an empty hole")
                .with_help("write `{{` for a brace"));
        }
        // Tokens of the expression part.
        let mut sub = Lexer::new(expr_text, self.base + expr_lo);
        sub.in_hole = true;
        sub.run()?;
        sub.tokens.pop(); // its Eof
        let mut tokens = sub.tokens;
        let eof_at = self.base + expr_hi;
        tokens.push(Token {
            tok: Tok::Eof,
            span: Span::new(eof_at, eof_at),
            glued: true,
            newline_before: false,
        });
        // Options.
        let options = if self.peek() == Some(':') {
            self.bump();
            Some(self.hole_options(open)?)
        } else {
            None
        };
        if self.peek() != Some('}') {
            return Err(self
                .err(open, self.pos, "this hole is not closed")
                .with_help("end it with `}`"));
        }
        self.bump();
        Ok(Hole {
            tokens,
            options,
            span: self.span(open, self.pos),
        })
    }

    /// Reads `[[fill]align][+][0][width][.precision][type]` up to the `}`.
    fn hole_options(&mut self, open: usize) -> Result<String, Diagnostic> {
        let lo = self.pos;
        let mut chars: Vec<char> = Vec::new();
        loop {
            match self.peek() {
                None | Some('\n') | Some('"') => {
                    return Err(self
                        .err(open, self.pos, "this hole is not closed")
                        .with_help("end it with `}`"));
                }
                Some('}') => break,
                Some('{') => {
                    let at = self.pos;
                    return Err(self
                        .err(at, at + 1, "a width is literal digits")
                        .with_help("pad the value into a `String` in a `let` before the literal"));
                }
                Some('\\') => {
                    let at = self.pos;
                    self.bump();
                    let c = self.escape(at)?;
                    let is_fill = chars.is_empty() && matches!(self.peek(), Some('<' | '>' | '^'));
                    if !is_fill || c == '{' || c == '}' {
                        return Err(self.err(
                            at,
                            self.pos,
                            "an escape in the options of a hole is valid only as the fill",
                        ));
                    }
                    chars.push(c);
                }
                Some(c) => {
                    self.bump();
                    chars.push(c);
                }
            }
        }
        let s: String = chars.iter().collect();
        if chars.first() == Some(&':') && chars.get(1).is_some_and(|c| is_ident_start(*c)) {
            let path = &self.src[open + 1..self.pos];
            let last = path
                .rsplit("::")
                .next()
                .unwrap_or(path)
                .to_ascii_lowercase();
            return Err(self
                .err(open, self.pos + 1, "a format hole holds no `::` path")
                .with_help(format!("`let {last} = {path};` before the literal")));
        }
        if !valid_options(&chars) {
            return Err(self
                .err(
                    lo,
                    self.pos,
                    format!("`{s}` are not valid options of a hole"),
                )
                .with_help("the options are `[[fill]align][+][0][width][.precision][type]`"));
        }
        Ok(s)
    }
}

fn valid_options(c: &[char]) -> bool {
    let mut i = 0;
    let is_align = |c: char| matches!(c, '<' | '>' | '^');
    if c.len() >= 2 && is_align(c[1]) {
        i = 2;
    } else if !c.is_empty() && is_align(c[0]) {
        i = 1;
    }
    if c.get(i) == Some(&'+') {
        i += 1;
    }
    if c.get(i) == Some(&'0') {
        i += 1;
    }
    while c.get(i).is_some_and(|d| d.is_ascii_digit()) {
        i += 1;
    }
    if c.get(i) == Some(&'.') {
        i += 1;
        let start = i;
        while c.get(i).is_some_and(|d| d.is_ascii_digit()) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if c.get(i)
        .is_some_and(|t| matches!(t, '?' | 'x' | 'X' | 'b' | 'o' | 'e'))
    {
        i += 1;
    }
    i == c.len()
}

/// `1e9` written as an integer with `_` separators, when it is one.
fn integer_spelling(text: &str) -> Option<String> {
    let (m, e) = text.split_once('e')?;
    let exp: u32 = e.trim_start_matches('+').parse().ok()?;
    if exp > 30 {
        return None;
    }
    let digits = format!("{}{}", m.replace('_', ""), "0".repeat(exp as usize));
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('_');
        }
        out.push(ch);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        lex(src)
            .unwrap()
            .tokens
            .into_iter()
            .map(|t| t.tok)
            .collect()
    }

    fn error(src: &str) -> String {
        lex(src).unwrap_err().message
    }

    #[test]
    fn numbers() {
        assert!(matches!(
            &kinds("1_000")[0],
            Tok::Int {
                value: Some(1000),
                ..
            }
        ));
        assert!(matches!(
            &kinds("0xFF_FF")[0],
            Tok::Int {
                value: Some(0xFFFF),
                ..
            }
        ));
        assert!(matches!(&kinds("6.674e-11")[0], Tok::Float { .. }));
        assert_eq!(kinds("1.max")[1], Tok::P(P::Dot));
        assert_eq!(kinds("0..10")[1], Tok::P(P::DotDot));
        let t = kinds("t.0.1");
        assert!(matches!(&t[2], Tok::Int { value: Some(0), .. }));
        assert!(matches!(&t[4], Tok::Int { value: Some(1), .. }));
        assert_eq!(
            error("5u8"),
            "`5u8` is a number directly followed by `u`; Ofan has no literal suffixes"
        );
        assert_eq!(error("1__0"), "`_` may stand only between two digits");
        assert_eq!(error("1_ "), "`_` may stand only between two digits");
        assert_eq!(
            error("1e9"),
            "`1e9` is neither a float nor an integer literal"
        );
    }

    #[test]
    fn suffixed_operators_are_one_token() {
        assert_eq!(kinds("a +% b")[1], Tok::P(P::PlusWrap));
        assert_eq!(kinds("a +|= b")[1], Tok::P(P::PlusSatEq));
        assert_eq!(kinds("a >>= b")[1], Tok::P(P::ShrEq));
    }

    #[test]
    fn comments() {
        let src = "a\n##\nblock\n##\nb ## not a block\n## one line\n##\nc";
        let names: Vec<Tok> = kinds(src);
        assert_eq!(
            names,
            vec![
                Tok::Ident("a".into()),
                Tok::Ident("b".into()),
                Tok::Ident("c".into()),
                Tok::Eof
            ]
        );
    }

    #[test]
    fn format_holes() {
        let t = kinds(r#"f"{n::>5} {{x}}""#);
        let Tok::FStr(parts) = &t[0] else { panic!() };
        let FPart::Hole(h) = &parts[0] else { panic!() };
        assert_eq!(h.options.as_deref(), Some(":>5"));
        assert_eq!(parts[1], FPart::Text(" {x}".into()));
    }
}
