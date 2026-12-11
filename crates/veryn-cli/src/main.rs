//! `veryn` command-line entry point.
//!
//! A0 skeleton: no commands exist yet. `veryn analyze` arrives in CP1a
//! (IMPLEMENTATION_PLAN.md §10). Until then the binary refuses to run with the
//! usage-error code (64, §7.11) instead of exiting 0, so it can never be mistaken
//! for a passing analysis.

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("veryn: no commands are implemented yet (A0 skeleton)");
    ExitCode::from(64)
}
