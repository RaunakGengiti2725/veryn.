use serde::Serialize;
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "../perf/metadata.rs"]
mod metadata;
#[path = "../../tests/readme_matrix/render.rs"]
pub mod render;

#[derive(Serialize)]
struct Report<'a> {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<String>,
    date: String,
    machine: metadata::Machine,
    params: serde_json::Value,
    results: Vec<Row<'a>>,
    raw: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Row<'a> {
    Group {
        status: &'a str,
        lanes: usize,
        names: Vec<&'a str>,
    },
    Total {
        status: &'static str,
        lanes: usize,
        passed: usize,
        failed: usize,
        unsupported: usize,
        not_run: usize,
    },
}

pub fn group(readme: &str) -> Result<Vec<Row<'_>>, String> {
    let (_, table) = readme
        .split_once("\n| Lane | Status | Passed | Failed | Unsupported | Not run |\n")
        .ok_or("missing lane table")?;
    let (table, after) = table.split_once("\n\n").ok_or("missing lane legend")?;
    let mut rows = table.lines();
    if rows.next() != Some("| --- | --- | ---: | ---: | ---: | ---: |") {
        return Err("invalid lane table separator".into());
    }
    // Start with the legend so a status with no lanes still has a row.
    let mut groups = Vec::new();
    for entry in after.lines().next().ok_or("missing legend")?.split(". ") {
        let (status, _) = entry.split_once(": ").ok_or("invalid lane legend")?;
        if status.is_empty() || groups.iter().any(|(name, _)| *name == status) {
            return Err("empty or duplicate lane status".into());
        }
        groups.push((status, Vec::new()));
    }
    let mut totals = [0usize; 4];
    let mut lanes = 0;
    for row in rows {
        let fields: Vec<_> = row.split('|').map(str::trim).collect();
        let ["", name, status, passed, failed, unsupported, not_run, ""] = fields[..] else {
            return Err(format!("invalid lane row: {row}"));
        };
        if name.is_empty() {
            return Err("empty lane name".into());
        }
        let (_, names) = groups
            .iter_mut()
            .find(|(key, _)| *key == status)
            .ok_or_else(|| format!("unknown lane status: {status}"))?;
        names.push(name);
        for (sum, count) in totals
            .iter_mut()
            .zip([passed, failed, unsupported, not_run])
        {
            *sum = sum
                .checked_add(count.parse().map_err(|_| format!("invalid count: {row}"))?)
                .ok_or("lane count overflow")?;
        }
        lanes += 1;
    }
    if lanes == 0 {
        return Err("empty lane table".into());
    }
    let mut results = Vec::new();
    for (status, mut names) in groups {
        names.sort_unstable();
        results.push(Row::Group {
            status,
            lanes: names.len(),
            names,
        });
    }
    let [passed, failed, unsupported, not_run] = totals;
    results.push(Row::Total {
        status: "total",
        lanes,
        passed,
        failed,
        unsupported,
        not_run,
    });
    Ok(results)
}

pub fn line(matrix: Result<render::Rendered, String>) -> Result<String, String> {
    let matrix = matrix?;
    let results = group(&matrix.readme)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    serde_json::to_string(&Report {
        schema: "verynbench/0",
        metric: "B1",
        harness: "veryn-cli/benches/breadth",
        veryn_version: env!("CARGO_PKG_VERSION"),
        commit: metadata::commit(),
        date: metadata::utc(now.as_secs()),
        machine: metadata::machine(),
        params: serde_json::json!({"source":"fixtures/conformance/matrix.tsv"}),
        results,
        raw: None,
    })
    .map_err(|e| e.to_string())
}

pub fn execute(mut args: impl Iterator<Item = OsString>, out: &mut dyn Write) -> ExitCode {
    if args.any(|arg| arg != "--bench") {
        eprintln!("usage: cargo bench -p veryn-cli --bench breadth");
        return ExitCode::from(64);
    }
    let result = line(render::from_root(Path::new(metadata::ROOT)))
        .and_then(|text| writeln!(out, "{text}").map_err(|e| e.to_string()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
