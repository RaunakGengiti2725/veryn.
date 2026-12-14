//! `cargo bench -p veryn-cli --bench determinism -- [--threads LIST] [--seeds N] [--raw PATH] [DIR ...]`
//!
//! Compare one reference per fixture with each worker count (default 1,2,4,10)
//! and shuffle seed (1 through N, default 8). Use relative paths for the JSON
//! report. The optional tab-separated raw log records every invocation.

use std::process::ExitCode;

#[path = "determinism/run.rs"]
mod run;

#[allow(clippy::print_stdout)]
fn main() -> ExitCode {
    let Ok(args) = run::parse(std::env::args().skip(1)) else {
        eprintln!("usage: determinism [--threads LIST] [--seeds N] [--raw PATH] [DIR ...]");
        return ExitCode::from(64);
    };
    let (status, output) = run::outcome(run::soak(&args));
    match output {
        Ok(line) => println!("{line}"),
        Err(error) => eprintln!("{error}"),
    }
    ExitCode::from(status)
}
