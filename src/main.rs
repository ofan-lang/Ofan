use std::io::{BufWriter, IsTerminal, LineWriter, Write};
use std::process::ExitCode;

use ofan::diag::line_col;
use ofan::run::Ended;
use ofan::{CheckOutcome, Diagnostic, Severity, Span, check, normalized_text, run};

const USAGE: &str = "usage: ofan check <file.ofan>
       ofan run <file.ofan>";

/// The exit code of a program that a failure ended.
const FAILED: u8 = 101;
/// The exit code when a part of the language is not implemented yet.
const UNSUPPORTED: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, path) = match args.as_slice() {
        [cmd, path] if cmd == "check" || cmd == "run" => (cmd, path),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read `{path}`: {e}");
            return ExitCode::from(2);
        }
    };
    if cmd == "run" {
        run_file(path, &source)
    } else {
        check_file(path, &source)
    }
}

/// A place as `file:line:column`.
fn at(path: &str, source: &str, span: Span) -> String {
    let (line, col) = line_col(&normalized_text(source), span.lo);
    format!("{path}:{line}:{col}")
}

fn report(path: &str, source: &str, diags: Vec<Diagnostic>) {
    for d in diags {
        let kind = match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        eprintln!("{}: {kind}: {}", at(path, source, d.span), d.message);
        if let Some(help) = d.help {
            eprintln!("  help: {help}");
        }
    }
}

fn check_file(path: &str, source: &str) -> ExitCode {
    match check(source) {
        CheckOutcome::Accepted => ExitCode::SUCCESS,
        CheckOutcome::Rejected(diags) => {
            report(path, source, diags);
            ExitCode::FAILURE
        }
        CheckOutcome::Unsupported(why) => {
            eprintln!("note: {why}");
            ExitCode::from(UNSUPPORTED)
        }
        CheckOutcome::Incomplete(span, why) => {
            eprintln!("{}: {why}", at(path, source, span));
            ExitCode::from(UNSUPPORTED)
        }
    }
}

fn run_file(path: &str, source: &str) -> ExitCode {
    let stdout = std::io::stdout();
    // A person sees each line when it is written. A file or a pipe gets larger pieces.
    let mut out: Box<dyn Write + Send> = if stdout.is_terminal() {
        Box::new(LineWriter::new(stdout))
    } else {
        Box::new(BufWriter::new(stdout))
    };
    let mut input = std::io::BufReader::new(std::io::stdin());
    match run::run(source, &mut input, &mut *out, &mut std::io::stderr()) {
        Ended::Exit(code) => ExitCode::from(code as u8),
        Ended::Rejected(diags) => {
            report(path, source, diags);
            ExitCode::FAILURE
        }
        Ended::Unsupported(span, what) => {
            let place = at(path, source, span);
            eprintln!("{place}: `ofan run` does not support this yet: {what}");
            eprintln!("  the program did not start");
            ExitCode::from(UNSUPPORTED)
        }
        Ended::Failed(span, message) => {
            eprintln!("{message} at {}", at(path, source, span));
            ExitCode::from(FAILED)
        }
        Ended::Gap(span, message) => {
            let place = at(path, source, span);
            eprintln!("{place}: {message}");
            eprintln!("  `ofan check` should have reported this and cannot do it yet");
            ExitCode::from(UNSUPPORTED)
        }
    }
}
