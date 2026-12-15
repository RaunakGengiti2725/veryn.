#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "../benches/hook_latency/run.rs"]
mod run;

use run::{Delivery, Project, Sample, Summary, aggregate, measure, parse, validate};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;

const CONTEXT: &[u8] = b"veryn. (advisory, not a review): fixture";

fn delivery(stdout: &[u8]) -> Delivery {
    Delivery {
        success: true,
        stdout: stdout.to_vec(),
        stderr: vec![],
    }
}

fn sample(ms: f64, timed: bool) -> Sample {
    Sample {
        timed,
        ms,
        outputs: vec![delivery(CONTEXT)],
    }
}

fn summary(values: &[f64]) -> Summary<'static> {
    aggregate("claude", values.iter().map(|&ms| Ok(sample(ms, true)))).unwrap()
}

#[test]
fn hook_projects_have_unique_roots() {
    let projects: Vec<_> = (0..64).map(|_| Project::new("claude").unwrap()).collect();
    let roots: BTreeSet<_> = projects.iter().map(Project::root).collect();
    assert_eq!(roots.len(), 64);
}

#[test]
fn hook_nearest_rank_percentiles() {
    let values: Vec<_> = (0..20).map(|i| f64::from(1 + (i * 7 + 3) % 20)).collect();
    for (input, expected) in [
        (values.as_slice(), [10., 19., 20.]),
        (&[4.][..], [4., 4., 4.]),
        (&[5., 1.][..], [1., 5., 5.]),
    ] {
        let s = summary(input);
        assert_eq!([s.p50_ms, s.p95_ms, s.p99_ms], expected.map(Some));
        assert_eq!(s.first_ms, Some(input[0]));
    }
}

#[test]
fn hook_empty_samples_are_none() {
    let s = summary(&[]);
    assert_eq!(s.samples, 0);
    assert_eq!(
        [s.first_ms, s.p50_ms, s.p95_ms, s.p99_ms, s.min_ms, s.max_ms],
        [None; 6]
    );
}

#[test]
fn hook_sample_validation_reasons() {
    let mut bad = delivery(b"");
    bad.stderr.push(1);
    bad.success = false;
    assert_eq!(validate(std::slice::from_ref(&bad), None), Err("Exit"));
    bad.success = true;
    assert_eq!(validate(&[bad], None), Err("Stderr"));
    assert_eq!(validate(&[delivery(b"")], None), Err("NoContext"));
    assert_eq!(
        validate(&[delivery(b"{}")], Some(CONTEXT)),
        Err("NoVerdict")
    );
    let mut drift = delivery(CONTEXT);
    drift.stdout.push(b'!');
    assert_eq!(validate(&[drift], Some(CONTEXT)), Err("Drift"));
    assert_eq!(validate(&[delivery(CONTEXT)], Some(CONTEXT)), Ok(CONTEXT));
    assert!(validate(&[delivery(b"x"), delivery(CONTEXT)], None).is_err());
    assert_eq!(
        validate(&[delivery(b""), delivery(CONTEXT)], None),
        Ok(CONTEXT)
    );
    let mut early = delivery(b"");
    early.stderr.push(1);
    assert_eq!(validate(&[early, delivery(CONTEXT)], None), Err("Stderr"));
}

#[test]
fn hook_warmup_not_timed() {
    let inputs = [
        sample(1000., false),
        sample(1000., false),
        sample(1., true),
        sample(2., true),
        sample(3., true),
    ];
    let s = aggregate("cursor", inputs.into_iter().map(Ok)).unwrap();
    assert_eq!(s.samples, 3);
    assert_eq!(
        (s.first_ms, s.p99_ms, s.max_ms),
        (Some(1.), Some(3.), Some(3.))
    );
}

fn options(s: &str) -> run::Args {
    parse(s.split_whitespace().map(String::from)).unwrap()
}

fn assert_keys(line: &str, object: &Value, keys: &[&str]) {
    assert_eq!(object.as_object().unwrap().len(), keys.len());
    let mut rest = line;
    for key in keys {
        assert!(object.get(*key).is_some(), "{key}");
        rest = rest.split_once(&format!("\"{key}\":")).unwrap().1;
    }
}

#[test]
fn hook_line_keys_match_bm0() {
    let lines = measure(
        &options("--provider claude --runs 1 --warmup 0"),
        Project::new,
    );
    let line = lines[0].as_ref().unwrap();
    let parsed: Value = serde_json::from_str(line).unwrap();
    assert_keys(line, &parsed, &bench_docs::RESULT_KEYS);
    assert_eq!(parsed["schema"], "verynbench/0");
    assert_eq!(parsed["metric"], "P1");
    assert_eq!(parsed["harness"], "veryn-cli/benches/hook_latency");
    assert!(parsed["raw"].is_null());
    let result = &parsed["results"][0];
    assert_keys(
        line.split_once("\"results\":").unwrap().1,
        result,
        &[
            "provider",
            "events",
            "project",
            "samples",
            "first_ms",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "min_ms",
            "max_ms",
            "context_bytes",
        ],
    );
}

#[test]
fn hook_args_rejected() {
    for s in [
        "--runs 0",
        "--runs 1001",
        "--warmup 11",
        "--provider vim",
        "--unknown x",
        "--runs",
        "--warmup",
        "--provider",
    ] {
        assert!(
            parse(s.split_whitespace().map(String::from)).is_err(),
            "{s}"
        );
    }
    let args = options("--bench");
    assert_eq!(
        (args.runs, args.warmup, args.provider.as_str()),
        (20, 2, "all")
    );
}

#[test]
fn hook_one_bad_sample_voids_provider() {
    for bad in [3, 1] {
        let series = (0..5).map(|i| {
            let mut observation = sample(1., i >= 2);
            if i == bad {
                observation.outputs[0].stdout.push(b'!');
            }
            Ok(observation)
        });
        let error = aggregate("codex", series)
            .err()
            .expect("invalid series must not produce a summary");
        assert_eq!(
            error,
            format!("veryn-bench: hook_latency codex sample {bad}: Drift")
        );
    }
}

#[test]
fn hook_no_verdict_prints_no_line() {
    let lines = measure(
        &options("--provider claude --runs 2 --warmup 0"),
        |provider| {
            let project = Project::new(provider)?;
            fs::write(project.root().join("policy.toml"), b"not a policy")?;
            Ok(project)
        },
    );
    assert_eq!(
        lines,
        [Err(
            "veryn-bench: hook_latency claude sample 0: Stderr".to_string()
        )]
    );
}

#[test]
fn hook_latency_smoke_all_providers() {
    let lines = measure(&options("--runs 2 --warmup 1"), Project::new);
    assert_eq!(lines.len(), 3);
    for (line, provider) in lines.into_iter().zip(["claude", "cursor", "codex"]) {
        let parsed: Value = serde_json::from_str(&line.unwrap()).unwrap();
        assert_eq!(parsed["params"]["provider"], "all");
        assert_eq!(parsed["results"].as_array().unwrap().len(), 1);
        let result = &parsed["results"][0];
        assert_eq!(result["provider"], provider);
        assert_eq!(
            result["events"],
            if provider == "cursor" {
                "afterFileEdit+postToolUse"
            } else {
                "PostToolUse"
            }
        );
        assert_eq!(result["samples"], 2);
        assert!(result["context_bytes"].as_u64().unwrap() > 0);
        let times = ["min_ms", "p50_ms", "p95_ms", "p99_ms", "max_ms"]
            .map(|key| result[key].as_f64().unwrap());
        assert!(times.windows(2).all(|w| w[0] <= w[1]));
    }
}

#[test]
fn padded_args_rejected() {
    for args in ["--project vim", "--project"] {
        assert!(parse(args.split_whitespace().map(String::from)).is_err());
    }
}

#[test]
fn padded_counts_sources() {
    fn walk(
        root: &std::path::Path,
        dir: &std::path::Path,
        paths: &mut BTreeSet<std::path::PathBuf>,
    ) {
        let mut files = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, paths);
            } else {
                files += 1;
                paths.insert(path.strip_prefix(root).unwrap().to_owned());
            }
        }
        assert!(files <= 50);
    }
    let a = Project::padded("claude").unwrap();
    let b = Project::padded("claude").unwrap();
    let mut left = BTreeSet::new();
    let mut right = BTreeSet::new();
    walk(a.root(), a.root(), &mut left);
    walk(b.root(), b.root(), &mut right);
    assert_eq!(left, right);
    let mut bytes = 0;
    let mut stems = BTreeSet::new();
    for path in &left {
        let text = fs::read_to_string(a.root().join(path)).unwrap();
        assert_eq!(text, fs::read_to_string(b.root().join(path)).unwrap());
        if path.extension().unwrap() == "ts" {
            assert!(stems.insert(path.file_stem().unwrap()), "{path:?}");
            bytes += text.len() as u64;
        }
        if path.starts_with("pad") {
            assert!(text.starts_with("// Synthetic padding."));
            assert!((40..=80).contains(&text.lines().count()));
            assert_eq!(text.matches("export function pad_").count(), 3);
            let import = text.lines().nth(1).unwrap().split('"').nth(1).unwrap();
            let target = a
                .root()
                .join(path.parent().unwrap())
                .join(import)
                .with_extension("ts");
            assert!(target.is_file());
            assert_ne!(target.file_name(), path.file_name());
        }
    }
    assert_eq!(stems.len(), 5000);
    let size = a.size.unwrap();
    assert_eq!(size.sources, 5000);
    assert_eq!(size.source_bytes, bytes);
}

#[test]
fn padded_cpu_lines() {
    for (input, expected, rest) in [
        ("real 1.05\nuser 0.12\nsys 0.03\n", Some(150.), ""),
        ("user 0.12\nsys 0.03\n", None, ""),
        ("real 1.05\nuser -0.12\nsys 0.03\n", None, ""),
        (
            "warning\nreal 1.05\nuser 0.12\nsys 0.03\n",
            Some(150.),
            "warning\n",
        ),
        ("real 1.05\nuser 0,12\nsys 0.03\n", None, ""),
    ] {
        let mut stderr = input.as_bytes().to_vec();
        assert_eq!(run::padded::cpu_ms(&mut stderr), expected);
        assert_eq!(
            stderr,
            if expected.is_some() { rest } else { input }.as_bytes()
        );
    }
}

#[test]
fn padded_padding_is_inert() {
    for provider in ["claude", "cursor", "codex"] {
        let advisory = |project: Project| {
            let outputs = project
                .events(provider)
                .iter()
                .map(|event| run::send(provider, event, false).unwrap())
                .collect::<Vec<_>>();
            validate(&outputs, None).unwrap().to_vec()
        };
        let small = advisory(Project::with_sources(provider, 12).unwrap());
        assert_eq!(
            small,
            advisory(Project::with_sources(provider, 60).unwrap()),
            "{provider}"
        );
        assert_eq!(
            small,
            advisory(Project::new(provider).unwrap()),
            "{provider}"
        );
    }
}

#[test]
fn padded_rejects_silent_or_unknown_timeout() {
    for (kind, reason) in ["Exit", "Stderr", "Timeout", "Timeout", "NoContext", "Drift"]
        .into_iter()
        .enumerate()
    {
        for bad in [1, 4] {
            let series =
                (0..7).map(|i| {
                    let mut s = sample(i as f64, i >= 2);
                    if i == bad {
                        let out = &mut s.outputs[0];
                        match kind {
                            0 => out.success = false,
                            1 => out.stderr.push(1),
                            2 => out.stderr = b"veryn: hook timed out or stopped".to_vec(),
                            3 => out.stdout =
                                b"veryn. (advisory, not a review): Unknown, time budget exceeded"
                                    .to_vec(),
                            4 => out.stdout.clear(),
                            _ => out.stdout.push(b'!'),
                        }
                    }
                    Ok(s)
                });
            let s = run::summarize(
                "claude",
                series,
                Some(run::padded::Size {
                    sources: 5000,
                    source_bytes: 1,
                }),
                &mut None,
            )
            .unwrap();
            assert_eq!(s.samples, 5);
            assert_eq!(s.valid, Some(if bad == 1 { 5 } else { 4 }));
            assert_eq!(s.rejected.unwrap(), [(reason, 1)].into());
            assert_eq!(
                [s.first_ms, s.p50_ms, s.p95_ms, s.p99_ms, s.min_ms, s.max_ms],
                [None; 6]
            );
        }
    }
}

fn padded_lines() -> Vec<Result<String, String>> {
    measure(
        &options("--project padded-5000 --runs 1 --warmup 0"),
        |provider| Project::with_sources(provider, 60),
    )
}

#[test]
fn padded_line_keys() {
    let lines = padded_lines();
    let line = lines[0].as_ref().unwrap();
    let parsed: Value = serde_json::from_str(line).unwrap();
    assert_keys(line, &parsed, &bench_docs::RESULT_KEYS);
    assert_eq!(
        parsed["harness"],
        "veryn-cli/benches/hook_latency/padded-5000"
    );
    assert_eq!(parsed["params"]["project"], "padded-5000");
    let result = &parsed["results"][0];
    let body = line.split_once("\"results\":").unwrap().1;
    assert_keys(
        body,
        result,
        &[
            "provider",
            "events",
            "project",
            "samples",
            "valid",
            "rejected",
            "first_ms",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "min_ms",
            "max_ms",
            "context_bytes",
            "sources",
            "source_bytes",
            "cpu",
        ],
    );
    assert_eq!(result["project"], "synthetic padded-5000");
    assert_eq!(result["sources"], 60);
    assert!(result["source_bytes"].as_u64().unwrap() > 0);
    if std::path::Path::new("/usr/bin/time").is_file() {
        assert!(result["cpu"].is_object());
        assert_keys(
            body.split_once("\"cpu\":").unwrap().1,
            &result["cpu"],
            &["samples", "p50_ms", "p95_ms", "resolution_ms"],
        );
        assert_eq!(result["cpu"]["samples"], 1);
        assert_eq!(result["cpu"]["resolution_ms"], 10);
    } else {
        assert!(result["cpu"].is_null());
    }
}

#[test]
fn padded_default_params_unchanged() {
    for flag in ["", "--project basic"] {
        let lines = measure(
            &options(&format!("--provider claude --runs 1 --warmup 0 {flag}")),
            Project::new,
        );
        let line = lines[0].as_ref().unwrap();
        let parsed: Value = serde_json::from_str(line).unwrap();
        assert_keys(line, &parsed["params"], &["runs", "warmup", "provider"]);
        assert_eq!(parsed["harness"], "veryn-cli/benches/hook_latency");
    }
}

#[test]
fn padded_smoke() {
    let lines = padded_lines();
    assert_eq!(lines.len(), 3);
    for (line, provider) in lines.into_iter().zip(["claude", "cursor", "codex"]) {
        let parsed: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let result = &parsed["results"][0];
        assert_eq!(result["provider"], provider);
        assert_eq!(result["samples"], 1);
        assert_eq!(result["valid"], 1);
        assert_eq!(result["rejected"], serde_json::json!({}));
        for field in ["first_ms", "p50_ms", "p95_ms", "p99_ms", "min_ms", "max_ms"] {
            assert!(result[field].is_number());
        }
    }
}

#[test]
fn padded_reports_every_rejection_and_still_emits_a_line() {
    let results = measure(
        &options("--provider claude --project padded-5000 --runs 2 --warmup 1"),
        |provider| {
            let project = Project::with_sources(provider, 12)?;
            fs::write(project.root().join("policy.toml"), b"not a policy")?;
            Ok(project)
        },
    );
    let has_time = std::path::Path::new("/usr/bin/time").is_file();
    assert_eq!(results.len(), 2 + usize::from(has_time));
    assert_eq!(
        results[0].as_ref().unwrap_err(),
        "veryn-bench: hook_latency claude: Stderr: 3"
    );
    if has_time {
        assert_eq!(
            results[1].as_ref().unwrap_err(),
            "veryn-bench: hook_latency claude: cpu Stderr: 3"
        );
    }
    let line: Value = serde_json::from_str(results.last().unwrap().as_ref().unwrap()).unwrap();
    let result = &line["results"][0];
    assert_eq!(result["samples"], 2);
    assert_eq!(result["valid"], 0);
    assert_eq!(result["rejected"], serde_json::json!({"Stderr":3}));
    assert!(result["cpu"].is_null());
    assert!(result["p95_ms"].is_null());
}
