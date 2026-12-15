use std::process::ExitCode;

#[path = "martian/run.rs"]
mod run;

fn main() -> ExitCode {
    run::execute(std::env::args_os().skip(1), &mut std::io::stdout().lock())
}
