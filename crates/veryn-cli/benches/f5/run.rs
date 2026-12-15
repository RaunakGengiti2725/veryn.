//! Aggregate the analyzer's existing states without exporting repository identities.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_verify::policy::{self, EntryTarget};

#[path = "../../../veryn-lang/tests/shared_scope_wave1/digest.rs"]
mod digest;
#[path = "../perf/metadata.rs"]
mod metadata;

type Result<T> = std::result::Result<T, &'static str>;
type Roots<'a> = BTreeSet<(&'a str, &'a str, u32)>;

fn roots(policy: &policy::Policy) -> Result<Roots<'_>> {
    policy
        .entrypoints()
        .iter()
        .map(|entry| {
            let EntryTarget::Symbol(name) = &entry.target else {
                return Err("unsupported Export entrypoint");
            };
            let n = entry.disambiguator.ok_or("Symbol without disambiguator")?;
            Ok((entry.file.as_str(), name.as_str(), n))
        })
        .collect()
}

fn array<'a>(v: &'a Value, key: &str) -> Result<&'a [Value]> {
    v[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or("missing report array")
}

#[derive(Default)]
struct Counts<'a> {
    handlers: usize,
    unknown: usize,
    candidates: usize,
    established: usize,
    other_state: usize,
    other: usize,
    causes: BTreeMap<&'a str, (usize, usize)>,
}

impl<'a> Counts<'a> {
    fn add(&mut self, report: &'a Value, handlers: &Roots<'_>) -> Result<()> {
        for finding in array(report, "obligations")? {
            let root = &finding["slice_root"];
            let key = (
                root["repo_path"].as_str().ok_or("missing root file")?,
                root["qualified_symbol"]
                    .as_str()
                    .ok_or("missing root symbol")?,
                root["disambiguator"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("missing root disambiguator")?,
            );
            if !handlers.contains(&key) {
                self.other += 1;
                continue;
            }
            self.handlers += 1;
            let state = &finding["state"];
            if !state.as_object().is_some_and(|o| o.len() == 1) {
                self.other_state += 1;
            } else if let Some(list) = state["Unknown"].as_array() {
                let Some(names) = list
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<BTreeSet<_>>>()
                else {
                    self.other_state += 1;
                    continue;
                };
                self.unknown += 1;
                for &cause in &names {
                    let (listing, only) = self.causes.entry(cause).or_default();
                    *listing += 1;
                    *only += usize::from(names.len() == 1);
                }
            } else {
                match state["Resolved"].as_str() {
                    Some("StaticCandidate") => self.candidates += 1,
                    Some("EstablishedUnderModel") => self.established += 1,
                    _ => self.other_state += 1,
                }
            }
        }
        Ok(())
    }
}

pub fn row(report: &Value, policy: &policy::Policy, label: &str) -> Result<Value> {
    if report["policy_status"] != "loaded" {
        return Err("policy not loaded");
    }
    let handlers = roots(policy)?;
    let mut c = Counts::default();
    c.add(&report["analysis"], &handlers)?;
    let mut failed = false;
    let mut unmatched = 0;
    if let Some(shared) = report.get("shared") {
        for file in shared.as_object().ok_or("invalid shared map")?.values() {
            failed |= !file["failure"].is_null();
            if !file["report"].is_null() {
                c.add(&file["report"], &handlers)?;
            } else if file["failure"].is_null() {
                return Err("missing shared report");
            }
            // Unmatched observations carry no slice root.
            unmatched += array(file, "unmatched")?.len();
        }
    }
    let coverage = &report["coverage"];
    let mut source_files = 0u64;
    let mut languages = Vec::new();
    for item in array(coverage, "languages")? {
        let files = item["files"].as_u64().ok_or("invalid language count")?;
        source_files = source_files
            .checked_add(files)
            .ok_or("file count overflow")?;
        let name = item["language"].as_str().ok_or("missing language")?;
        languages.push((std::cmp::Reverse(files), name));
    }
    let language = languages
        .into_iter()
        .min()
        .map_or("unknown", |(_, name)| name);
    // Unknown suffixes can contain project-specific text.
    let language = match language {
        "typescript" => "TypeScript",
        "javascript" => "JavaScript",
        "python" => "Python",
        s if s.starts_with("unknown:") => "unknown",
        s => s,
    };
    let skipped = array(coverage, "files")?
        .iter()
        .filter(|f| f["status"] == "skipped")
        .count();
    let mut causes: Vec<_> = c.causes.into_iter().collect();
    causes.sort_by_key(|&(name, (listing, _))| (std::cmp::Reverse(listing), name));
    let causes: Vec<_> = causes
        .into_iter()
        .map(|(cause, (listing, only))| json!({ "cause":cause,"listing":listing,"only":only }))
        .collect();
    let incomplete: Vec<_> = failed
        .then_some("shared_route_failure")
        .into_iter()
        .collect();
    assert_eq!(
        c.handlers,
        c.unknown + c.candidates + c.established + c.other_state
    );
    let share = if c.handlers == 0 || failed {
        None
    } else {
        Some((c.unknown * 1000 + c.handlers / 2) / c.handlers)
    };
    Ok(json!({
        "label": label,
        "language": language,
        "source_files": source_files,
        "handler_obligations": c.handlers,
        "unknown": c.unknown,
        "unknown_share_permille": share,
        "static_candidate": c.candidates,
        "established_under_model": c.established,
        "other_state": c.other_state,
        "other_obligations": c.other,
        "syntax_sinks": array(report, "syntax_sinks")?.len(),
        "shared_unmatched": unmatched,
        "skipped_files": skipped,
        "incomplete": incomplete,
        "causes": causes
    }))
}

#[derive(serde::Serialize)]
struct Line {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<String>,
    date: String,
    machine: Value,
    params: Value,
    results: [Value; 1],
    raw: Option<String>,
}

pub fn line(bytes: &[u8], text: &str, label: &str) -> Result<String> {
    if label.len() > 40
        || !label.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b' ')
    {
        return Err("invalid label");
    }
    let policy = policy::parse(text).map_err(|_| "invalid policy")?;
    let report = serde_json::from_slice(bytes).map_err(|_| "invalid analyze JSON")?;
    let result = row(&report, &policy, label)?;
    let mut machine = json!(metadata::machine());
    // The F5 line contains integers only. Load is optional in the machine schema.
    machine["load_average"] = Value::Null;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid clock")?;
    serde_json::to_string(&Line {
        schema: "verynbench/0",
        metric: "F5",
        harness: "f5",
        veryn_version: env!("CARGO_PKG_VERSION"),
        commit: metadata::commit(),
        date: metadata::utc(now.as_secs()),
        machine,
        params: json!({
            "label": label,
            "policy_sha256": &digest::sha256(text.as_bytes())[..8],
            "command": "veryn analyze <root> --coverage --format json"
        }),
        results: [result],
        raw: None,
    })
    .map_err(|_| "serialization failed")
}

fn measure(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    const USAGE: &str = "expected --root DIR --policy DIR/policy.toml --label NAME --out FILE";
    let mut options = BTreeMap::new();
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            continue;
        }
        if !matches!(
            arg.to_str(),
            Some("--root" | "--policy" | "--label" | "--out")
        ) || options.insert(arg, args.next().ok_or(USAGE)?).is_some()
        {
            return Err(USAGE);
        }
    }
    let mut take = |key: &str| options.remove(std::ffi::OsStr::new(key)).ok_or(USAGE);
    let root = PathBuf::from(take("--root")?);
    let policy = PathBuf::from(take("--policy")?);
    let label = take("--label")?;
    let out = PathBuf::from(take("--out")?);
    let actual = root.join("policy.toml");
    if policy.canonicalize().map_err(|_| USAGE)? != actual.canonicalize().map_err(|_| USAGE)? {
        return Err(USAGE);
    }
    let text = fs::read_to_string(&actual).map_err(|_| "cannot read policy")?;
    let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(["--coverage", "--format", "json"])
        .output()
        .map_err(|_| "cannot run analyzer")?;
    if !output.status.success() {
        return Err("analysis failed");
    }
    if fs::read(&actual).as_deref().ok() != Some(text.as_bytes()) {
        return Err("policy changed");
    }
    let record = line(&output.stdout, &text, label.to_str().ok_or(USAGE)?)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .map_err(|_| "cannot open output")?;
    writeln!(file, "{record}").map_err(|_| "cannot append result")
}

pub fn execute(args: impl Iterator<Item = OsString>) -> ExitCode {
    match measure(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("f5: {message}");
            ExitCode::FAILURE
        }
    }
}
