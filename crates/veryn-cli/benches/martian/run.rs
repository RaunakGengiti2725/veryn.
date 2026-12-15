use serde_json::json;
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::Path,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "convert.rs"]
mod convert;
#[path = "../perf/metadata.rs"]
mod metadata;
#[path = "score.rs"]
mod score;

const PIN: &str = "e0891d4e1223461ed592be4d3f26d852f3b16b9a";
const HEADER: &str = "tool\tpr\tkind\tid\tcategory\tdedup_group\tmatched";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run(args: &[OsString], out: &mut impl Write) -> Result<()> {
    match args {
        [cmd, data, root, dest, path]
            if cmd == "convert" && data == "--data" && dest == "--out" =>
        {
            fs::write(path, convert::table(Path::new(root))?)?;
        }
        [cmd, flag, path] if cmd == "score" && flag == "--verdicts" => {
            let table = fs::read_to_string(path)?;
            let scores = score::pooled(&table)?;
            let date = metadata::utc(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs());
            let commit = metadata::commit();
            let machine = metadata::machine();
            for ((tool, profile), results) in scores {
                let line = json!({
                    "schema":"verynbench/0", "metric":"B2", "harness":"veryn-cli/benches/martian",
                    "veryn_version":env!("CARGO_PKG_VERSION"), "date":date, "commit":commit,
                    "machine":machine, "raw":null,
                    "params":{"dataset_commit":PIN, "judge":"martian-published-opus-4-5", "profile":profile, "tool":tool},
                    "results":results
                });
                writeln!(out, "{line}")?;
            }
        }
        _ => {
            return Err(
                "expected convert --data <dir> --out <tsv> or score --verdicts <tsv>".into(),
            );
        }
    }
    Ok(())
}

pub fn execute(args: impl Iterator<Item = OsString>, out: &mut impl Write) -> ExitCode {
    let mut args: Vec<_> = args.collect();
    if args.last().is_some_and(|arg| arg == "--bench") {
        args.pop();
    }
    match run(&args, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("martian: {error}");
            ExitCode::FAILURE
        }
    }
}
