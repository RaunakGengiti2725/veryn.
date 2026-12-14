//! VerynBench S1 (false-PASS soundness) and S2 (Unknown rate) benchmark harness.
//!
//! Reuses the conformance corpus and harness modules directly. The
//! `CATALOG_DIGEST` pin from `tests/conformance.rs` is omitted because the
//! byte-identical `fixtures/conformance/matrix.tsv` drift guard is stronger:
//! any disagreement with the reviewed matrix aborts scoring and exits 1.

#[path = "../tests/conformance/bindings.rs"]
#[allow(dead_code, unused_imports)]
mod bindings;
#[path = "../tests/conformance/catalog.rs"]
#[allow(dead_code, unused_imports)]
mod catalog;
#[path = "../tests/conformance/mutations.rs"]
#[allow(dead_code, unused_imports)]
mod mutations;
#[path = "../tests/conformance/oxc.rs"]
#[allow(dead_code, unused_imports)]
mod oxc;
#[path = "../tests/conformance/policy.rs"]
#[allow(dead_code, unused_imports)]
mod policy;
#[path = "../tests/conformance/results.rs"]
#[allow(dead_code, unused_imports)]
mod results;
#[path = "../tests/conformance/shared.rs"]
#[allow(dead_code, unused_imports)]
mod shared;

#[path = "soundness/pipeline.rs"]
mod pipeline;
#[path = "soundness/score.rs"]
mod score;

use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::ExitCode;

use pipeline::{CORPUS, load_corpus, run_pipeline};
use score::{RunMeta, Z_95, detect_commit, detect_machine, now_rfc3339};

fn parse_args() -> Result<Option<String>, String> {
    let mut args = env::args().skip(1);
    let mut raw: Option<String> = None;
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            continue;
        }
        if arg == "--raw" {
            let Some(path) = args.next() else {
                return Err("missing value for --raw".into());
            };
            if path.is_empty() || path == "--bench" {
                return Err("missing value for --raw".into());
            }
            if Path::new(&path).is_absolute() {
                return Err("--raw path must be relative".into());
            }
            raw = Some(path);
            continue;
        }
        if let Some(path) = arg.strip_prefix("--raw=") {
            if path.is_empty() {
                return Err("empty value for --raw".into());
            }
            if Path::new(path).is_absolute() {
                return Err("--raw path must be relative".into());
            }
            raw = Some(path.to_owned());
            continue;
        }
        return Err(format!("unknown argument: {arg}"));
    }
    Ok(raw)
}

fn main() -> ExitCode {
    let raw = match parse_args() {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("{err}");
            eprintln!("usage: soundness [--raw PATH]");
            return ExitCode::from(64);
        }
    };

    let date = now_rfc3339();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let meta = RunMeta {
        veryn_version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: detect_commit(&repo_root),
        date,
        machine: detect_machine(),
        corpus: "fixtures/conformance".to_owned(),
        lanes: 0,
        scenarios: 0,
        matrix_blake3: String::new(),
        z: Z_95,
        raw: raw.clone(),
    };

    let corpus = load_corpus();
    let matrix_path = Path::new(CORPUS).join("matrix.tsv");
    let matrix_bytes = match fs::read(&matrix_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("failed to read fixtures/conformance/matrix.tsv: {err}");
            return ExitCode::from(1);
        }
    };

    let output = match run_pipeline(&corpus, &matrix_bytes, &meta) {
        Ok(output) => output,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };

    if let Some(path) = raw
        && let Err(err) = fs::write(&path, &output.raw_tsv)
    {
        eprintln!("failed to write raw TSV to {path}: {err}");
        return ExitCode::from(1);
    }

    let mut stdout = io::stdout().lock();
    if let Err(err) =
        writeln!(stdout, "{}", output.s1_line).and_then(|()| writeln!(stdout, "{}", output.s2_line))
    {
        eprintln!("failed to write results to stdout: {err}");
        return ExitCode::from(1);
    }
    for line in &output.summary.offending {
        eprintln!("{line}");
    }

    ExitCode::from(u8::try_from(output.exit_code).unwrap_or(1))
}
