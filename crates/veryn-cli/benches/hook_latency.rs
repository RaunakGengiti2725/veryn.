//! Measure edit-to-verdict latency on synthetic hook events.
//! `cargo bench -p veryn-cli --bench hook_latency -- [--runs N] [--warmup W] [--provider claude|cursor|codex|all] [--project basic|padded-5000]`

use std::process::ExitCode;

#[path = "hook_latency/run.rs"]
mod run;

#[allow(clippy::print_stdout)]
fn main() -> ExitCode {
    let Ok(args) = run::parse(std::env::args().skip(1)) else {
        eprintln!(
            "usage: hook_latency [--runs N] [--warmup W] [--provider claude|cursor|codex|all] [--project basic|padded-5000]"
        );
        return ExitCode::from(64);
    };
    let mut status = ExitCode::SUCCESS;
    let setup = if args.project.is_some() {
        run::Project::padded
    } else {
        run::Project::new
    };
    for result in run::measure(&args, setup) {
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
