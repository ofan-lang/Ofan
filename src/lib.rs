//! The Ofan compiler front end.
//!
//! The front end is being rebuilt against *The Ofan Reference* (see `docs/reference/`).
//! Its first goal is `ofan check`: accept exactly the programs the reference accepts and
//! reject the others with the error the reference gives.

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

/// A diagnostic: what went wrong and, when the reference defines one, how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub help: Option<String>,
}

/// Checks one source file.
pub fn check(_source: &str) -> CheckOutcome {
    CheckOutcome::Unsupported("the front end is not implemented yet")
}
