use std::process::ExitCode;

use ofan::{CheckOutcome, check};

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
    match check(&source) {
        CheckOutcome::Accepted => ExitCode::SUCCESS,
        CheckOutcome::Rejected(diags) => {
            for d in diags {
                eprintln!("error: {}", d.message);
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
