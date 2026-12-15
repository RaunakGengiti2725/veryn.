use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "bench_docs.rs"]
mod bench_docs;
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

#[test]
fn martian_negative_pairs_follow_seed_order() {
    let mut reviews = json!({});
    for tool in ["coderabbit", "greptile-v4-1", "qodo-extended-v2"] {
        reviews["a"][tool] = json!({
            "true_positives":[], "false_negatives":[{"golden_comment":"golden"}],
            "false_positives":[{"candidate":"second"},{"candidate":"first"},
                {"candidate":"third"},{"candidate":"second"}]
        });
    }
    let data = serde_json::from_value(reviews).unwrap();
    let template = "{golden_comment}:{candidate}";
    let selected = run::sample(&data, template, false, 9).unwrap();
    assert_eq!(
        selected.into_iter().collect::<Vec<_>>(),
        [
            "golden:first",
            "golden:third",
            "golden:first",
            "golden:second",
            "golden:second",
            "golden:third",
            "golden:third",
            "golden:first",
            "golden:second"
        ]
    );
    assert!(run::sample(&data, template, false, 10).is_err());
}

#[test]
fn martian_prompt_is_exact() {
    let template = "G: {golden_comment}\nC: {candidate}\nExample: {{\"match\": true}}";
    assert_eq!(
        run::fill(template, "literal {candidate}", "{{text}}\n").unwrap(),
        "G: literal {candidate}\nC: {{text}}\n\nExample: {\"match\": true}"
    );
    assert!(run::fill("no slots", "a", "b").is_err());
}

#[test]
fn martian_reply_parsing_matches_reference() {
    for text in [
        " \n```json\n{\"match\":true}\n``` trailing",
        "```\n{\"match\":true}\n```",
        "{\"match\":true,\"confidence\":2}",
    ] {
        assert_eq!(run::verdict(text.as_bytes()), Some(true));
    }
    assert_eq!(run::verdict(br#"{"match":false}"#), Some(false));
    for text in [
        "Answer: {\"match\":true}",
        "{\"match\":\"true\"}",
        "[{\"match\":true}]",
        "",
    ] {
        assert_eq!(run::verdict(text.as_bytes()), None);
    }
}

#[cfg(unix)]
fn fake(dir: &Temp) -> String {
    let script = dir.0.join("judge.sh");
    fs::write(
        &script,
        r#"set -eu
base=$(dirname "$0")
pwd -P > "$base/cwd"
ls -A1 > "$base/files"
cd "$base"
test "$1" = --model && test "$2" = fake || exit 2
input=$(cat)
printf '%s\n' "$input" >> calls
touch refused
prior=$(grep -Fxc -- "$input" refused || test $? = 1)
test "$(grep -Fxc -- "$input" calls)" -le "$((prior + 1))" || exit 3
case "$input" in
  bad) echo 'Answer: {"match":false}'; exit 0 ;;
  invalid) echo '{"match":"true"}'; exit 0 ;;
  failed) echo '{"reasoning":"x","match":true,"confidence":1}'; exit 4 ;;
  prose) echo 'The candidate adds a rate limit.'; exit 0 ;;
  zero) echo ' Claude AI usage limit reached'; exit 0 ;;
  quota)
    if ! test -f open; then
      printf '%s\n' "$input" >> refused
      echo 'refused'
      if test "$prior" = 0; then
        echo "You've hit your session limit" >&2
      else
        echo 'usage limit' >&2
      fi
      exit 5
    fi
    answer=true ;;
  yes*) answer=true ;;
  *) answer=false ;;
esac
printf '{"reasoning":"example","match":%s,"confidence":1}' "$answer"
"#,
    )
    .unwrap();
    format!("/bin/sh {} --model fake", script.display())
}

#[cfg(unix)]
#[test]
fn martian_cache_hit_makes_no_judge_call() {
    let dir = Temp::new();
    let judge = fake(&dir);
    let cache = dir.0.join("cache");
    let pairs = [(true, "yes".into()), (false, "no".into())];
    let first = run::calibrate(&pairs, &cache, &judge).unwrap();
    assert_eq!(first["calls"], 2);
    assert_eq!(first["score"], 1000);
    assert_eq!(first["passed"], true);
    let second = run::calibrate(&pairs, &cache, &judge).unwrap();
    assert_eq!(second["calls"], 0);
    assert_eq!(second["score"], 1000);
    assert_eq!(
        fs::read_to_string(dir.0.join("calls")).unwrap(),
        "yes\nno\n"
    );
    assert!(cache.join(format!("{}.txt", run::sha256(b"yes"))).exists());
    assert!(run::calibrate(&pairs, &cache, "different").is_err());
}

#[cfg(unix)]
#[test]
fn martian_unparsed_judge_reply_nulls_score() {
    let dir = Temp::new();
    let pairs = [
        (true, "bad".into()),
        (false, "invalid".into()),
        (true, "failed".into()),
        (false, "no".into()),
    ];
    let cache = dir.0.join("cache");
    let judge = fake(&dir);
    for calls in [4, 0] {
        let row = run::calibrate(&pairs, &cache, &judge).unwrap();
        assert_eq!(row["calls"], calls);
        assert_eq!(row["judge_unparsed"], 2);
        assert_eq!(row["judge_failed"], 1);
        assert_eq!(row["fn"], 2);
        assert_eq!(row["fp"], 1);
        assert_eq!(row["agreement_permille"], 250);
        assert_eq!(row["kappa_permille"], -500);
        assert!(row["score"].is_null());
        assert_eq!(row["passed"], false);
    }
}

#[cfg(unix)]
#[test]
fn martian_same_judge_for_every_tool() {
    let dir = Temp::new();
    let mut reviews = json!({});
    for pr in ["z", "a"] {
        for tool in ["coderabbit", "greptile-v4-1", "qodo-extended-v2"] {
            reviews[pr][tool] = json!({
                "true_positives":[{"golden_comment":pr,"matched_candidate":tool}],
                "false_negatives":[], "false_positives":[{"candidate":"other"}]
            });
        }
    }
    let data = serde_json::from_value(reviews).unwrap();
    let template = "yes {golden_comment} {candidate}";
    let prompts = run::sample(&data, template, true, 4).unwrap();
    let pairs: Vec<_> = prompts.into_iter().map(|p| (true, p)).collect();
    let row = run::calibrate(&pairs, &dir.0.join("cache"), &fake(&dir)).unwrap();
    assert_eq!(row["tp"], 4);
    assert!(row["kappa_permille"].is_null());
    assert_eq!(row["passed"], false);
    assert_eq!(
        fs::read_to_string(dir.0.join("calls")).unwrap(),
        "yes a coderabbit\nyes a greptile-v4-1\nyes a qodo-extended-v2\nyes z coderabbit\n"
    );
    assert_eq!(
        run::sample(&data, template, false, 1).unwrap()[0],
        "yes a other"
    );
    assert!(run::sample(&data, template, true, 7).is_err());
}

#[cfg(unix)]
#[test]
fn martian_kappa_boundary_and_budget() {
    let dir = Temp::new();
    let judge = fake(&dir);
    let cache = dir.0.join("cache");
    let mut pairs = vec![(true, "yes".to_owned()); 201];
    assert!(run::calibrate(&pairs, &cache, &judge).is_err());
    assert!(!dir.0.join("calls").exists());
    pairs.truncate(100);
    pairs.extend(vec![(false, "no".to_owned()); 100]);
    for pair in &mut pairs[60..100] {
        pair.1 = "no".into();
    }
    let row = run::calibrate(&pairs, &cache, &judge).unwrap();
    assert_eq!(row["kappa_permille"], 600);
    assert_eq!(row["passed"], true);
    pairs[59].1 = "no".into();
    let row = run::calibrate(&pairs, &cache, &judge).unwrap();
    assert_eq!(row["kappa_permille"], 590);
    assert_eq!(row["passed"], false);
}

#[cfg(unix)]
#[test]
fn martian_quota_stops_before_next_prompt() {
    let dir = Temp::new();
    let judge = fake(&dir);
    let cache = dir.0.join("cache");
    let pairs = [(true, "quota".into()), (false, "no".into())];
    for n in 1..=2 {
        let error = run::calibrate(&pairs, &cache, &judge).unwrap_err();
        assert!(error.to_string().contains("resume"));
        assert_eq!(
            fs::read_to_string(dir.0.join("calls")).unwrap(),
            "quota\n".repeat(n)
        );
        let hash = run::sha256(b"quota");
        assert_eq!(
            fs::read_to_string(cache.join(format!("{hash}.quota-{n}"))).unwrap(),
            if n == 1 {
                "refused\nYou've hit your session limit\n"
            } else {
                "refused\nusage limit\n"
            }
        );
    }
    fs::write(dir.0.join("open"), "").unwrap();
    for calls in [2, 0] {
        let row = run::calibrate(&pairs, &cache, &judge).unwrap();
        assert_eq!(row["calls"], calls);
        assert_eq!(row["judge_failed"], 0);
        assert_eq!(row["judge_refused"], 2);
        assert_eq!(row["score"], 1000);
    }
    assert_eq!(
        fs::read_to_string(dir.0.join("calls")).unwrap(),
        "quota\nquota\nquota\nno\n"
    );
}

#[cfg(unix)]
#[test]
fn martian_exit_zero_usage_limit_still_stops_the_run() {
    let dir = Temp::new();
    let cache = dir.0.join("cache");
    let pairs = [(true, "zero".into()), (false, "no".into())];
    let error = run::calibrate(&pairs, &cache, &fake(&dir)).unwrap_err();
    assert!(error.to_string().contains("resume"));
    assert_eq!(fs::read_to_string(dir.0.join("calls")).unwrap(), "zero\n");
    let hash = run::sha256(b"zero");
    assert_eq!(
        fs::read_to_string(cache.join(format!("{hash}.quota-1"))).unwrap(),
        " Claude AI usage limit reached\n"
    );
}

#[cfg(unix)]
#[test]
fn martian_prose_about_limits_is_not_a_refusal() {
    let dir = Temp::new();
    let judge = fake(&dir);
    for calls in [1, 0] {
        let row = run::calibrate(&[(true, "prose".into())], &dir.0.join("cache"), &judge).unwrap();
        assert_eq!(row["calls"], calls);
        assert_eq!(row["judge_unparsed"], 1);
        assert_eq!(row["judge_refused"], 0);
        assert!(row["score"].is_null());
    }
}

#[cfg(unix)]
#[test]
fn martian_interrupted_call_is_not_repeated() {
    let dir = Temp::new();
    let judge = fake(&dir);
    let cache = dir.0.join("cache");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("judge.txt"), &judge).unwrap();
    fs::write(
        cache.join(format!("{}.txt", run::sha256(b"yes"))),
        r#"{"match":true}"#,
    )
    .unwrap();
    let row = run::calibrate(&[(true, "yes".into())], &cache, &judge).unwrap();
    assert_eq!(row["judge_failed"], 1);
    assert_eq!(row["calls"], 0);
    assert!(row["score"].is_null());
    assert!(!dir.0.join("calls").exists());
}

#[cfg(unix)]
#[test]
fn martian_judge_runs_isolated() {
    assert_eq!(
        run::DEFAULT_JUDGE,
        "claude -p --safe-mode --no-session-persistence --tools= --system-prompt-file system.txt --model claude-sonnet-5-5"
    );
    let dir = Temp::new();
    let judge = fake(&dir);
    let cache = dir.0.join("cache");
    let pairs = [(true, "yes".into())];
    run::calibrate(&pairs, &cache, &judge).unwrap();
    let cwd = cache.join("judge").canonicalize().unwrap();
    assert_eq!(
        fs::read_to_string(dir.0.join("cwd")).unwrap().trim(),
        cwd.to_str().unwrap()
    );
    assert_eq!(
        fs::read_to_string(dir.0.join("files")).unwrap(),
        "system.txt\n"
    );
    let system = cwd.join("system.txt");
    assert_eq!(
        fs::read_to_string(&system).unwrap(),
        "You are a precise code review evaluator. Always respond with valid JSON."
    );
    fs::write(system, "changed").unwrap();
    assert!(run::calibrate(&pairs, &cache, &judge).is_err());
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
    let sha = run::sha256(&fs::read(dir.join("verdicts.tsv")).unwrap());
    let provenance = fs::read_to_string(dir.join("PROVENANCE.md")).unwrap();
    assert!(
        provenance
            .lines()
            .any(|line| line == format!("TSV SHA-256: `{sha}`"))
    );
}
