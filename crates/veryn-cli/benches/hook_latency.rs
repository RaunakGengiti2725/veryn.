//! Measure edit-to-verdict latency on synthetic hook events.
//! `cargo bench -p veryn-cli --bench hook_latency -- [--runs N] [--warmup W] [--provider claude|cursor|codex|all]`

use std::process::ExitCode;

#[path = "hook_latency/run.rs"]
mod run;

#[allow(clippy::print_stdout)]
fn main() -> ExitCode {
    let Ok(args) = run::parse(std::env::args().skip(1)) else {
        eprintln!(
            "usage: hook_latency [--runs N] [--warmup W] [--provider claude|cursor|codex|all]"
        );
        return ExitCode::from(64);
    };
    let mut status = ExitCode::SUCCESS;
    for result in run::measure(&args, run::Project::new) {
        match result {
            Ok(line) => println!("{line}"),
            Err(error) => {
                eprintln!("{error}");
                status = ExitCode::FAILURE;
            }
        }
    }
    status
}
