use std::{io, process::ExitCode};

#[path = "perf/run.rs"]
mod run;

fn main() -> ExitCode {
    run::execute(std::env::args().skip(1), &mut io::stdout().lock())
}
