use std::process::ExitCode;

use ofan::{CheckOutcome, Severity, check, diag::line_col, normalized_text};

const USAGE: &str = "usage: ofan check <file.ofan>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd == "check" => run_check(path),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run_check(path: &str) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read `{path}`: {e}");
            return ExitCode::from(2);
        }
    };
    let text = normalized_text(&source);
    match check(&source) {
        CheckOutcome::Accepted => ExitCode::SUCCESS,
        CheckOutcome::Rejected(diags) => {
            for d in diags {
                let (line, col) = line_col(&text, d.span.lo);
                let kind = match d.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                };
                eprintln!("{path}:{line}:{col}: {kind}: {}", d.message);
                if let Some(help) = d.help {
                    eprintln!("  help: {help}");
                }
            }
            ExitCode::FAILURE
        }
        CheckOutcome::Unsupported(why) => {
            eprintln!("note: {why}");
            ExitCode::from(3)
        }
    }
}
