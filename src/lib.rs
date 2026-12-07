//! The Ofan compiler front end.
//!
//! The front end is being rebuilt against *The Ofan Reference* (see `docs/reference/`).
//! Its first goal is `ofan check`: accept exactly the programs the reference accepts and
//! reject the others with the error the reference gives.
//!
//! Today it reads a file (Part 1) and parses it (Parts 2 to 5). A file with a lexical or
//! syntax error is rejected. A file that parses is reported as unsupported, because name
//! resolution, types and ownership are not checked yet.

pub mod ast;
pub mod diag;
pub mod lexer;
pub mod parser;
pub mod token;

pub use diag::{Diagnostic, Severity, Span};

/// The result of checking one source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The program is valid.
    Accepted,
    /// The program is rejected with these diagnostics.
    Rejected(Vec<Diagnostic>),
    /// The checker cannot decide yet because a part of the language is not implemented.
    Unsupported(&'static str),
}

/// A parsed file, with the text its spans refer to and the warnings found so far.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub text: String,
    pub file: ast::File,
    pub warnings: Vec<Diagnostic>,
}

/// Reads and parses one source file. Stops at the first error.
pub fn parse(source: &str) -> Result<Parsed, Diagnostic> {
    let lexed = lexer::lex(source)?;
    let file = parser::parse_file(lexed.tokens, &lexed.text)?;
    Ok(Parsed {
        text: lexed.text,
        file,
        warnings: lexed.warnings,
    })
}

/// The text that diagnostic spans refer to: the source without a BOM, with CRLF read as LF.
pub fn normalized_text(source: &str) -> String {
    source
        .strip_prefix('\u{FEFF}')
        .unwrap_or(source)
        .replace("\r\n", "\n")
}

/// Checks one source file.
pub fn check(source: &str) -> CheckOutcome {
    match parse(source) {
        Err(d) => CheckOutcome::Rejected(vec![d]),
        Ok(_) => CheckOutcome::Unsupported("names, types and ownership are not checked yet"),
    }
}
