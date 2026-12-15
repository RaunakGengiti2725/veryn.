use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "../../veryn-lang/tests/shared_scope_wave1/digest.rs"]
mod digest;
#[path = "../benches/martian/run.rs"]
mod run;

const DATA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../benchmarks/martian/e0891d4"
);
const HEADER: &str = "tool\tpr\tkind\tid\tcategory\tdedup_group\tmatched\n";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "veryn-martian-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn score(path: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let args = [
        "score".into(),
        "--verdicts".into(),
        path.into(),
        "--bench".into(),
    ];
    assert_eq!(run::execute(args.into_iter(), &mut out), ExitCode::SUCCESS);
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn synthetic(rows: &str) -> Vec<Value> {
    let dir = Temp::new();
    let path = dir.0.join("table.tsv");
    fs::write(&path, format!("{HEADER}{rows}")).unwrap();
    score(&path)
}

fn result<'a>(rows: &'a [Value], tool: &str, profile: &str) -> &'a Value {
    &rows
        .iter()
        .find(|r| r["params"]["tool"] == tool && r["params"]["profile"] == profile)
        .unwrap()["results"]
}

#[test]
fn martian_scores_reproduce_published() {
    let rows = score(&Path::new(DATA).join("verdicts.tsv"));
    assert_eq!(rows.len(), 63);
    for row in &rows {
        for key in bench_docs::RESULT_KEYS {
            assert!(row.get(key).is_some());
        }
        assert_eq!(row["schema"], "verynbench/0");
        assert_eq!(row["metric"], "B2");
        assert_eq!(row["params"]["judge"], "martian-published-opus-4-5");
        assert_eq!(
            row["params"]["dataset_commit"],
            "e0891d4e1223461ed592be4d3f26d852f3b16b9a"
        );
    }
    for (tool, scores) in [
        // offline/analysis/benchmark_dashboard.json: Opus 4.5 overall_metrics, strict/core/all.
        (
            "coderabbit",
            [
                [87, 194, 52, 310, 626, 520],
                [94, 194, 64, 326, 595, 511],
                [103, 194, 70, 347, 595, 521],
            ],
        ),
        // offline/analysis/benchmark_dashboard.json: Opus 4.5 overall_metrics, strict/core/all.
        (
            "greptile-v4-1",
            [
                [75, 78, 64, 490, 540, 529],
                [81, 78, 77, 509, 513, 512],
                [89, 78, 84, 533, 514, 518],
            ],
        ),
        // offline/analysis/benchmark_dashboard.json: Opus 4.5 overall_metrics, strict/core/all.
        (
            "qodo-extended-v2",
            [
                [92, 50, 47, 648, 662, 659],
                [102, 50, 56, 671, 646, 651],
                [106, 50, 67, 679, 613, 625],
            ],
        ),
    ] {
        for (profile, [tp, fp, miss, p, r, f2]) in ["strict", "core", "all"].into_iter().zip(scores)
        {
            assert_eq!(
                result(&rows, tool, profile),
                &json!({"tp":tp,"fp":fp,"fn":miss,"precision_permille":p,"recall_permille":r,"f2_permille":f2}),
                "{tool} {profile}"
            );
        }
    }
}

#[test]
fn martian_dedup_sibling_is_not_fp() {
    let rows = synthetic(
        "t\tp\tgolden\t0\tbug\t\t1\nt\tp\tcandidate\t0\t\t0\t0\nt\tp\tcandidate\t1\t\t0\t1\n",
    );
    assert_eq!(result(&rows, "t", "core")["fp"], 0);
    assert_eq!(result(&rows, "t", "core")["f2_permille"], 1000);
}

#[test]
fn martian_matched_excluded_outside_profile() {
    let rows = synthetic("t\tp\tgolden\t0\tstyle\t\t1\nt\tp\tcandidate\t0\t\t0\t1\n");
    assert_eq!(result(&rows, "t", "core")["tp"], 0);
    assert_eq!(result(&rows, "t", "core")["fp"], 0);
    assert_eq!(result(&rows, "t", "all")["tp"], 1);
}

#[test]
fn martian_convert_is_deterministic() {
    let root = Temp::new();
    let offline = root.0.join("offline");
    let model = "anthropic_claude-opus-4-5-20251101";
    let dir = offline.join("results").join(model);
    let write = |path: PathBuf, data: Value| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data.to_string()).unwrap();
    };
    write(
        offline.join("analysis/benchmark_dashboard.json"),
        json!({"models":{model:{"tools":["t"]}}}),
    );
    write(
        offline.join("golden_comments/example.json"),
        json!([{"comments":[{"comment":"g","category":"api"}]}]),
    );
    write(
        dir.join("candidates.json"),
        json!({"p":{"t":[{"text":"a"},{"text":"b"},{"text":"c"}]}}),
    );
    write(
        dir.join("dedup_groups.json"),
        json!({"p":{"t":[[0,1],[2]]}}),
    );
    write(
        dir.join("evaluations.json"),
        json!({"p":{"t":{"skipped":false,"errors_count":0,"total_golden":1,"total_candidates":3,
        "true_positives":[{"golden_comment":"g","matched_candidate":"b"}],"false_negatives":[],"false_positives":[{"candidate":"c"}]}}}),
    );
    let convert = |name: &str| {
        let path = root.0.join(name);
        let args = [
            "convert".into(),
            "--data".into(),
            root.0.clone().into_os_string(),
            "--out".into(),
            path.clone().into_os_string(),
        ];
        assert_eq!(
            run::execute(args.into_iter(), &mut Vec::new()),
            ExitCode::SUCCESS
        );
        fs::read_to_string(path).unwrap()
    };
    let first = convert("one");
    assert_eq!(first, convert("two"));
    assert_eq!(
        first,
        format!(
            "{HEADER}t\tp\tcandidate\t0\t\t0\t1\nt\tp\tcandidate\t1\t\t0\t1\nt\tp\tcandidate\t2\t\t1\t0\nt\tp\tgolden\t0\tapi\t\t1\n"
        )
    );
}

#[test]
fn martian_invalid_verdicts_emit_no_scores() {
    let dir = Temp::new();
    let path = dir.0.join("invalid.tsv");
    for invalid in [
        "t\tp\tgolden\t0\tbug\t\t1\n",
        "t\tp\tgolden\t1\tunsupported\t\t1\n",
        "t\tp\tcandidate\t0\t\t0\t?\n",
    ] {
        fs::write(
            &path,
            format!("{HEADER}t\tp\tgolden\t0\tbug\t\t1\n{invalid}"),
        )
        .unwrap();
        let args = [
            "score".into(),
            "--verdicts".into(),
            path.clone().into_os_string(),
        ];
        let mut out = Vec::new();
        assert_eq!(run::execute(args.into_iter(), &mut out), ExitCode::FAILURE);
        assert!(out.is_empty());
    }
}

#[test]
fn martian_verdicts_tsv_matches_provenance() {
    let dir = Path::new(DATA);
    let sha = digest::sha256(&fs::read(dir.join("verdicts.tsv")).unwrap());
    let provenance = fs::read_to_string(dir.join("PROVENANCE.md")).unwrap();
    assert!(
        provenance
            .lines()
            .any(|line| line == format!("TSV SHA-256: `{sha}`"))
    );
}
