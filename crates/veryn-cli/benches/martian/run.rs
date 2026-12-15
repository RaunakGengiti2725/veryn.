use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env,
    ffi::OsString,
    fs,
    io::Write,
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "convert.rs"]
mod convert;
#[path = "../../../veryn-lang/tests/shared_scope_wave1/digest.rs"]
mod digest;
#[path = "../perf/metadata.rs"]
mod metadata;
#[path = "score.rs"]
mod score;

const PIN: &str = "e0891d4e1223461ed592be4d3f26d852f3b16b9a";
const HEADER: &str = "tool\tpr\tkind\tid\tcategory\tdedup_group\tmatched";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TEMPLATE_HASH: &str = "43882bd12af0f8f41cd284ff1dc248919f06895e25cdcd7fd50d7a80c53214fc";
pub(super) const DEFAULT_JUDGE: &str = "claude -p --safe-mode --no-session-persistence --tools= --system-prompt-file system.txt --model claude-sonnet-5-5";
const SYSTEM: &str = "You are a precise code review evaluator. Always respond with valid JSON.";
const TOOLS: [&str; 3] = ["coderabbit", "greptile-v4-1", "qodo-extended-v2"];

pub(super) fn sha256(bytes: &[u8]) -> String {
    digest::sha256(bytes)
}

pub(super) fn fill(template: &str, golden: &str, candidate: &str) -> Result<String> {
    let (before, rest) = template
        .split_once("{golden_comment}")
        .ok_or("missing golden slot")?;
    let (middle, after) = rest
        .split_once("{candidate}")
        .ok_or("missing candidate slot")?;
    let after = after.replace("{{", "{").replace("}}", "}");
    Ok(format!("{before}{golden}{middle}{candidate}{after}"))
}

#[derive(Deserialize)]
struct Review {
    true_positives: Vec<Positive>,
    false_negatives: Vec<Negative>,
    false_positives: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Positive {
    golden_comment: String,
    matched_candidate: String,
}

#[derive(Deserialize)]
struct Negative {
    golden_comment: String,
}

#[derive(Deserialize)]
struct Candidate {
    candidate: String,
}

type Reviews = BTreeMap<String, BTreeMap<String, Value>>;

// Requeue each nonempty stratum only after the others have had a turn.
fn cycle<T>(mut strata: VecDeque<VecDeque<T>>, limit: usize) -> VecDeque<T> {
    let mut result = VecDeque::new();
    while result.len() < limit
        && let Some(mut items) = strata.pop_front()
    {
        if let Some(item) = items.pop_front() {
            result.push_back(item);
        }
        if !items.is_empty() {
            strata.push_back(items);
        }
    }
    result
}

pub(super) fn sample(
    reviews: &Reviews,
    template: &str,
    positive: bool,
    limit: usize,
) -> Result<VecDeque<String>> {
    let mut tools = VecDeque::new();
    for tool in TOOLS {
        let mut prs = VecDeque::new();
        for (url, entries) in reviews {
            let review: Review =
                serde_json::from_value(entries.get(tool).ok_or("missing tool")?.clone())?;
            let mut pairs = BTreeMap::new();
            let mut add = |golden: &str, candidate: &str| -> Result<()> {
                let key = serde_json::to_vec(&[PIN, tool, url, golden, candidate])?;
                pairs.insert(sha256(&key), fill(template, golden, candidate)?);
                Ok(())
            };
            if positive {
                for item in &review.true_positives {
                    add(&item.golden_comment, &item.matched_candidate)?;
                }
            } else {
                let goldens = review
                    .true_positives
                    .iter()
                    .map(|p| &p.golden_comment)
                    .chain(review.false_negatives.iter().map(|n| &n.golden_comment));
                for golden in goldens {
                    for item in &review.false_positives {
                        add(golden, &item.candidate)?;
                    }
                }
            }
            prs.push_back(pairs.into_values().collect());
        }
        tools.push_back(cycle(prs, limit));
    }
    let selected = cycle(tools, limit);
    if selected.len() != limit {
        return Err("insufficient reference pairs".into());
    }
    Ok(selected)
}

fn prompts(root: &Path) -> Result<Vec<(bool, String)>> {
    let offline = root.join("offline");
    let script = fs::read_to_string(offline.join("code_review_benchmark/step3_judge_comments.py"))?;
    if !script.contains(&format!("\"content\": \"{SYSTEM}\"")) {
        return Err("unexpected judge system message".into());
    }
    let template = script
        .split_once("JUDGE_PROMPT = \"\"\"")
        .and_then(|(_, s)| s.split_once("\"\"\""))
        .ok_or("missing judge template")?
        .0;
    if sha256(template.as_bytes()) != TEMPLATE_HASH {
        return Err("unexpected judge template".into());
    }
    let data =
        fs::read(offline.join("results/anthropic_claude-opus-4-5-20251101/evaluations.json"))?;
    if sha256(&data) != "56e38e37ce5709885a1627a6979fef53048bb19735e792481ec7c8b767be726d" {
        return Err("unexpected reference evaluations".into());
    }
    let reviews = serde_json::from_slice(&data)?;
    let mut pairs = Vec::new();
    for positive in [true, false] {
        pairs.extend(
            sample(&reviews, template, positive, 100)?
                .into_iter()
                .map(|p| (positive, p)),
        );
    }
    // Independent reference implementation: SHA-256 over the 200 ordered hex prompt digests.
    let hashes: String = pairs.iter().map(|(_, p)| sha256(p.as_bytes())).collect();
    if sha256(hashes.as_bytes())
        != "9204c851fff44b227707f5ca1102a9f5ad96f6485f335d07844759ff4fadaa4f"
    {
        return Err("unexpected calibration sample".into());
    }
    Ok(pairs)
}

pub(super) fn verdict(raw: &[u8]) -> Option<bool> {
    let mut text = std::str::from_utf8(raw).ok()?.trim();
    if let Some(fenced) = text.strip_prefix("```") {
        let body = fenced.split("```").next()?;
        text = body.strip_prefix("json").unwrap_or(body).trim();
    }
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("match")?.as_bool()
}

fn refused(output: &std::process::Output) -> bool {
    if verdict(&output.stdout).is_some() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    if output.status.success() {
        return [
            "claude ai usage limit reached",
            "claude usage limit reached",
            "you've hit your",
        ]
        .iter()
        .any(|prefix| stdout.trim_start().starts_with(prefix));
    }
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    [
        "rate limit",
        "usage limit",
        "you've hit your",
        "quota exceeded",
    ]
    .iter()
    .any(|marker| stdout.contains(marker) || stderr.contains(marker))
}

fn judge_directory(cache: &Path) -> Result<std::path::PathBuf> {
    let dir = cache.join("judge");
    if !dir.try_exists()? {
        fs::create_dir(&dir)?;
    }
    if !dir.symlink_metadata()?.is_dir() {
        return Err("expected a judge directory".into());
    }
    let system = dir.join("system.txt");
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.path() != system || !entry.file_type()?.is_file() {
            return Err("unexpected file in judge directory".into());
        }
    }
    if !system.try_exists()? {
        fs::File::create_new(&system)?.write_all(SYSTEM.as_bytes())?;
    }
    if fs::read_to_string(system)? != SYSTEM {
        return Err("judge system message differs from cache".into());
    }
    Ok(dir)
}

fn refusal_count(cache: &Path, prompts: &BTreeSet<String>) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        if let Some((hash, number)) = entry.file_name().to_string_lossy().split_once(".quota-")
            && prompts.contains(hash)
            && number.parse::<usize>().is_ok_and(|n| n > 0)
            && entry.file_type()?.is_file()
        {
            count += 1;
        }
    }
    Ok(count)
}

pub(super) fn calibrate(pairs: &[(bool, String)], cache: &Path, judge: &str) -> Result<Value> {
    let args: Vec<_> = judge.split_whitespace().collect();
    let executable = args.first().ok_or("empty judge command")?;
    if pairs.len() > 200 || pairs.is_empty() {
        return Err("expected 1 to 200 pairs".into());
    }
    fs::create_dir_all(cache)?;
    let manifest = cache.join("judge.txt");
    if !manifest.try_exists()? {
        if fs::read_dir(cache)?.next().is_some() {
            return Err("unidentified calibration cache".into());
        }
        fs::File::create_new(&manifest)?.write_all(judge.as_bytes())?;
    }
    if fs::read_to_string(manifest)? != judge {
        return Err("judge command differs from cache".into());
    }
    let dir = judge_directory(cache)?;
    let mut hashes = BTreeSet::new();
    let mut table = [[0i64; 2]; 2];
    let mut calls = 0;
    let mut unparsed = 0;
    let mut failed = 0;
    for (expected, prompt) in pairs {
        let hash = sha256(prompt.as_bytes());
        let path = cache.join(format!("{hash}.txt"));
        hashes.insert(hash);
        let success = path.with_extension("ok");
        if !path.try_exists()? {
            // Reserve the prompt before starting the process. Never retry an interrupted call.
            let mut file = fs::File::create_new(&path)?;
            let mut child = Command::new(executable)
                .args(&args[1..])
                .current_dir(&dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            calls += 1;
            let sent = child
                .stdin
                .take()
                .ok_or("missing judge stdin")?
                .write_all(prompt.as_bytes());
            let output = child.wait_with_output()?;
            file.write_all(&output.stdout)?;
            if refused(&output) {
                file.write_all(&output.stderr)?;
                drop(file);
                let mut n = 1;
                while path.with_extension(format!("quota-{n}")).try_exists()? {
                    n += 1;
                }
                fs::rename(&path, path.with_extension(format!("quota-{n}")))?;
                return Err(format!(
                    "judge quota reached after {calls} new calls; run the same command again to resume"
                )
                .into());
            }
            if output.status.success() && sent.is_ok() {
                fs::File::create_new(&success)?;
            }
        }
        let actual = if !success.try_exists()? {
            failed += 1;
            !expected
        } else if let Some(value) = verdict(&fs::read(path)?) {
            value
        } else {
            unparsed += 1;
            !expected
        };
        table[usize::from(*expected)][usize::from(actual)] += 1;
    }
    let [[tn, fp], [fn_, tp]] = table;
    let n = tn + fp + fn_ + tp;
    let agree = tn + tp;
    let chance = (tn + fp) * (tn + fn_) + (tp + fn_) * (tp + fp);
    let numerator = n * agree - chance;
    let denominator = n * n - chance;
    let kappa = (denominator != 0)
        .then(|| numerator.signum() * ((1000 * numerator.abs() + denominator / 2) / denominator));
    let score = kappa.filter(|_| failed + unparsed == 0);
    Ok(
        json!({"pairs":n, "calls":calls, "tp":tp, "fn":fn_, "fp":fp, "tn":tn,
        "agreement_permille":(1000*agree+n/2)/n, "kappa_permille":kappa,
        "judge_unparsed":unparsed,"judge_failed":failed,"judge_refused":refusal_count(cache, &hashes)?,"score":score,
        "passed":score.is_some() && numerator*5 >= denominator*3}),
    )
}

#[derive(Serialize)]
struct Calibration {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<String>,
    date: String,
    machine: metadata::Machine,
    params: Value,
    results: [Value; 1],
    raw: Option<String>,
}

fn run(args: &[OsString], out: &mut impl Write) -> Result<()> {
    match args {
        [cmd, data, root, flag, cache]
            if cmd == "calibrate" && data == "--data" && flag == "--cache" =>
        {
            let judge = match env::var("VERYN_JUDGE_CMD") {
                Ok(value) => value,
                Err(env::VarError::NotPresent) => DEFAULT_JUDGE.to_string(),
                Err(error) => return Err(error.into()),
            };
            let model = judge
                .split_whitespace()
                .skip_while(|s| *s != "--model")
                .nth(1)
                .ok_or("judge command requires --model")?;
            let pairs = prompts(Path::new(root))?;
            let line = Calibration {
                schema: "verynbench/0",
                metric: "B2",
                harness: "veryn-cli/benches/martian",
                veryn_version: env!("CARGO_PKG_VERSION"),
                commit: metadata::commit(),
                date: metadata::utc(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs()),
                machine: metadata::machine(),
                params: json!({"dataset_commit":PIN,"seed":PIN,"tools":TOOLS,"judge_command":judge,
                    "judge_model":model,"prompt_sha256":TEMPLATE_HASH}),
                results: [calibrate(&pairs, Path::new(cache), &judge)?],
                raw: None,
            };
            writeln!(out, "{}", serde_json::to_string(&line)?)?;
        }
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
                "expected convert --data <dir> --out <tsv>, score --verdicts <tsv> or calibrate --data <dir> --cache <dir>".into(),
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
