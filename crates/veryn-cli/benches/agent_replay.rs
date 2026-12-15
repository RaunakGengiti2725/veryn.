#[path = "agent_replay/run.rs"]
mod run;

fn main() -> std::process::ExitCode {
    run::execute(std::env::args_os().skip(1))
}
