//! The Ofan compiler front end.
//!
//! The front end is being rebuilt against *The Ofan Reference* (see `docs/reference/`).
//! Its first goal is `ofan check`: accept exactly the programs the reference accepts and
//! reject the others with the error the reference gives.
//!
//! Today it reads a file (Part 1), parses it (Parts 2 to 5), resolves names (Parts 2.2 to
//! 3.9), type-checks part of it (starting at 2.1), finds what each returned borrow borrows
//! from (6.4), checks moves (6.1, 6.5) and borrows (6.2, 6.7, 6.8), and types each body
//! (Parts 4 and 5). A file with an error in one of these stages is rejected. A file that
//! passes them is reported as unsupported: a body that uses a part of the language without
//! types yet is not typed, and the ownership stages say nothing about the values they cannot
//! type, about uses that stay inside the body of a closure, or about what a stored format
//! literal borrows.
//!
//! `ofan run` executes a program from its typed bodies ([`run`]). It refuses a program that
//! uses something without support before running any of it.

pub mod ast;
pub mod body;
pub mod borrows;
pub mod code;
pub mod cover;
pub mod diag;
pub mod infer;
pub mod lexer;
pub mod moves;
pub mod native;
pub mod ops;
pub mod parser;
pub mod program;
pub mod resolve;
pub mod run;
pub mod sources;
pub mod token;
pub mod tree;
pub mod typeck;
pub mod types;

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
    /// A located part of the program is not supported yet. The program is not rejected, but
    /// it must not run (code 3).
    Incomplete(Span, String),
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
        Ok(parsed) => {
            let errors = resolve::resolve(&parsed.file);
            if !errors.is_empty() {
                return CheckOutcome::Rejected(errors);
            }
            let mut errors = typeck::check_types(&parsed.file);
            errors.extend(sources::check_sources(&parsed.file));
            let mut holes = Vec::new();
            if errors.is_empty() {
                let items = types::Items::collect(&parsed.file);
                let bodies = body::lower_file(&parsed.file, &items);
                let borrows = borrows::Rules::new(&items, &bodies);
                for body in &bodies {
                    holes.extend(body.holes.iter().cloned());
                    let moves = moves::check_moves(body, &items, &parsed.text);
                    // A moved place would show up again as a borrow error.
                    if moves.diags.is_empty() {
                        errors.extend(borrows.check(body, &moves.ended_moved, &parsed.text));
                    }
                    errors.extend(moves.diags);
                }
            }
            // A type error is reported once, by the first stage that finds it.
            if errors.is_empty() {
                let program = program::Program::collect(&parsed.file);
                let stops = infer::check_bodies(&program, &parsed.text);
                errors.extend(stops.into_iter().filter_map(|s| match s {
                    program::Stop::Error(d) => Some(d),
                    program::Stop::Unsupported(..) => None,
                }));
            }
            // An error always wins over a hole; a hole wins over the generic note.
            if !errors.is_empty() {
                CheckOutcome::Rejected(errors)
            } else if let Some(hole) = holes.into_iter().next() {
                CheckOutcome::Incomplete(hole.span, hole.message)
            } else {
                CheckOutcome::Unsupported(
                    "types, ownership and regions are only partly checked yet",
                )
            }
        }
    }
}
