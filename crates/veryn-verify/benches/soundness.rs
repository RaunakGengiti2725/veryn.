//! VerynBench S1 (false-PASS soundness) and S2 (Unknown rate) benchmark harness.
//!
//! Each corpus has a reviewed matrix. Drift in either aborts scoring.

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
#[allow(dead_code)]
mod pipeline;
#[path = "soundness/score.rs"]
mod score;

use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::ExitCode;

use pipeline::{CORPUS, SOUNDNESS, run_bench};
use score::{RunMeta, Z_95, detect_commit, detect_machine, now_rfc3339};

fn parse_args() -> Result<(Option<String>, Option<String>), String> {
    let mut args = env::args().skip(1);
    let mut raw = (None, None);
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            continue;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let slot = match flag {
            "--raw" => &mut raw.0,
            "--raw-s2" => &mut raw.1,
            _ => return Err(format!("unknown argument: {arg}")),
        };
        let path = inline
            .map(str::to_owned)
            .or_else(|| args.next())
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| format!("missing value for {flag}"))?;
        if path.is_empty() {
            return Err(format!("empty value for {flag}"));
        }
        if Path::new(&path).is_absolute() {
            return Err(format!("{flag} path must be relative"));
        }
        *slot = Some(path);
    }
    if raw.0.is_some() && raw.0 == raw.1 {
        return Err("raw output paths must differ".into());
    }
    Ok(raw)
}

fn main() -> ExitCode {
    let (raw, raw_s2) = match parse_args() {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("{err}");
            eprintln!("usage: soundness [--raw PATH] [--raw-s2 PATH]");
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
        corpus: String::new(),
        lanes: 0,
        scenarios: 0,
        matrix_blake3: String::new(),
        z: Z_95,
        raw: None,
    };

    let output = match run_bench(
        Path::new(SOUNDNESS),
        Path::new(CORPUS),
        &meta,
        raw.clone(),
        raw_s2.clone(),
    ) {
        Ok(output) => output,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };

    for (path, tsv) in [(raw, &output.s1_raw_tsv), (raw_s2, &output.s2_raw_tsv)] {
        if let Some(path) = path
            && let Err(err) = fs::write(&path, tsv)
        {
            eprintln!("failed to write raw TSV to {path}: {err}");
            return ExitCode::from(1);
        }
    }

    let mut stdout = io::stdout().lock();
    if let Err(err) =
        writeln!(stdout, "{}", output.s1_line).and_then(|()| writeln!(stdout, "{}", output.s2_line))
    {
        eprintln!("failed to write results to stdout: {err}");
        return ExitCode::from(1);
    }
    for line in &output.offending {
        eprintln!("{line}");
    }

    ExitCode::from(u8::try_from(output.exit_code).unwrap_or(1))
}
