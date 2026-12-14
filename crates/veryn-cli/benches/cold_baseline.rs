use std::process::ExitCode;

#[path = "cold_baseline/run.rs"]
mod run;

#[allow(clippy::print_stdout)]
fn main() -> ExitCode {
    let Ok(args) = run::parse(std::env::args().skip(1)) else {
        eprintln!("usage: cold_baseline [--runs 1..100] [--threads N] [DIR ...]");
        return ExitCode::from(64);
    };
    let mut status = ExitCode::SUCCESS;
    for dir in args.dirs {
        match run::measure(env!("CARGO_BIN_EXE_veryn"), &dir, args.runs, args.threads) {
            Ok(line) => println!("{line}"),
            Err(error) => {
                eprintln!("{}: {error}", dir.display());
                status = ExitCode::FAILURE;
            }
        }
    }
    status
}
