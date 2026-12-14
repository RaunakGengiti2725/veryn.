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
