use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt::{self, Write as _},
    fs,
    io::{self, Write as _},
    path::Path,
    process::ExitCode,
};
use veryn_core::canon::{ObjectWriter, ToCanonical, ValueWriter, Written, to_compact_document};

pub const USAGE: &str = "usage: veryn shadow <dir> --bot <login> [--format <summary|json>]";

fn parse(args: &[OsString]) -> Option<(&Path, &str, bool)> {
    let (mut dir, mut bot, mut format) = (None, None, None);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--bot") if bot.is_none() => {
                let login = iter.next()?.to_str()?;
                if login.is_empty() || login.chars().any(char::is_control) {
                    return None;
                }
                bot = Some(login);
            }
            Some("--format") if format.is_none() => {
                format = Some(match iter.next()?.to_str()? {
                    "summary" => false,
                    "json" => true,
                    _ => return None,
                });
            }
            _ if dir.is_none() && !arg.as_encoded_bytes().starts_with(b"-") => {
                dir = Some(Path::new(arg))
            }
            _ => return None,
        }
    }
    Some((dir?, bot?, format.unwrap_or(false)))
}

pub fn main(args: &[OsString]) -> ExitCode {
    let Some((dir, bot, json)) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    let result = tally(dir, bot).and_then(|report| {
        let document = if json {
            to_compact_document(&report)
        } else {
            report.summary()
        };
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(document.as_bytes())
            .and_then(|()| stdout.flush())
            .map_err(|e| e.to_string())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::summary::print_error(crate::summary::escape(&error));
            ExitCode::FAILURE
        }
    }
}

#[derive(Default)]
struct Counts {
    findings: u64,
    findings_both: u64,
    removed: u64,
    bot_comments: u64,
    comments_both: u64,
    bot_only_same_file: u64,
    unplaced: u64,
    other_comments: u64,
    shared_path: bool,
}

impl Counts {
    fn add(&mut self, pr: &Self) {
        self.findings += pr.findings;
        self.findings_both += pr.findings_both;
        self.removed += pr.removed;
        self.bot_comments += pr.bot_comments;
        self.comments_both += pr.comments_both;
        self.bot_only_same_file += pr.bot_only_same_file;
        self.unplaced += pr.unplaced;
        self.other_comments += pr.other_comments;
        self.shared_path |= pr.shared_path;
    }

    fn paths_disjoint(&self) -> bool {
        self.findings > 0 && self.bot_comments > 0 && !self.shared_path
    }

    fn veryn_only(&self) -> u64 {
        self.findings - self.findings_both
    }

    fn bot_only(&self) -> u64 {
        self.bot_comments - self.comments_both - self.unplaced
    }

    fn fields(&self, out: &mut ObjectWriter<'_>) {
        out.field("findings", &self.findings);
        out.field("findings_both", &self.findings_both);
        out.field("veryn_only", &self.veryn_only());
        out.field("removed", &self.removed);
        out.field("bot_comments", &self.bot_comments);
        out.field("comments_both", &self.comments_both);
        out.field("bot_only", &self.bot_only());
        out.field("bot_only_same_file", &self.bot_only_same_file);
        out.field("unplaced", &self.unplaced);
        out.field("other_comments", &self.other_comments);
    }
}

impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "findings {} (both {}, veryn only {}), removed {}, bot comments {} (both {}, bot only {} of which same file {}, unplaced {}), other comments {}",
            self.findings,
            self.findings_both,
            self.veryn_only(),
            self.removed,
            self.bot_comments,
            self.comments_both,
            self.bot_only(),
            self.bot_only_same_file,
            self.unplaced,
            self.other_comments
        )
    }
}

struct Finding {
    id: String,
    class: String,
    at: String,
    matched_comments: u64,
}

impl ToCanonical for Finding {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("id", &self.id);
            o.field("class", &self.class);
            o.field("at", &self.at);
            o.field("matched_comments", &self.matched_comments);
        })
    }
}

struct PullRequest {
    name: String,
    diff: &'static str,
    counts: Counts,
    entries: Vec<Finding>,
}

impl ToCanonical for PullRequest {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("name", &self.name);
            o.field("diff", self.diff);
            self.counts.fields(o);
            o.field("entries", &self.entries);
        })
    }
}

#[derive(Default)]
struct Total {
    prs: u64,
    incomplete_diffs: u64,
    counts: Counts,
}

impl ToCanonical for Total {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("prs", &self.prs);
            o.field("incomplete_diffs", &self.incomplete_diffs);
            self.counts.fields(o);
            o.field("paths_disjoint", &self.counts.paths_disjoint());
        })
    }
}

struct Report<'a> {
    bot: &'a str,
    prs: Vec<PullRequest>,
    total: Total,
}

impl ToCanonical for Report<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("schema", "veryn.shadow/0");
            o.field("overlap", "file and line");
            o.field("bot", self.bot);
            o.field("prs", &self.prs);
            o.field("total", &self.total);
        })
    }
}

impl Report<'_> {
    fn summary(&self) -> String {
        let mut text = format!(
            "veryn. shadow v0: overlap by file and line only, never a judgment of either reviewer\nbot: {}\n",
            crate::summary::escape(self.bot)
        );
        for pr in &self.prs {
            writeln!(
                text,
                "pr {}: {}, diff {}",
                crate::summary::escape(&pr.name),
                pr.counts,
                pr.diff.replace('_', " ")
            )
            .unwrap();
        }
        let n = self.total.prs;
        let k = self.total.incomplete_diffs;
        let rate = u128::from(self.total.counts.bot_comments) * 100 / u128::from(n);
        writeln!(
            text,
            "total: prs {n}, {}, bot comments per PR {}.{:02}, incomplete diffs {k}",
            self.total.counts,
            rate / 100,
            rate % 100
        )
        .unwrap();
        if k > 0 {
            writeln!(text, "note: {k} of {n} diffs are incomplete, not comparable or under a changed policy, so veryn findings for those PRs are not a full list").unwrap();
        }
        if self.total.counts.paths_disjoint() {
            text.push_str("note: no bot comment is in a file with a veryn finding; if veryn diff ran below the repository root the paths cannot match, so run it at the root\n");
        }
        text
    }
}

fn location(at: &str) -> Option<(&str, u32)> {
    let mut parts = at.rsplitn(3, ':');
    let column = parts.next()?.parse::<u32>().ok()?;
    let line = parts.next()?.parse::<u32>().ok()?;
    let path = parts.next()?;
    (column > 0 && line > 0 && !path.is_empty()).then_some((path, line))
}

fn optional_line(value: &Value) -> Result<Option<u32>, &'static str> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .map(Some)
        .ok_or("expected a positive line number")
}

// Keep finding order for output and index only the head locations for range lookups.
type Locations<'a> = BTreeMap<&'a str, BTreeMap<u32, Vec<usize>>>;

fn findings<'a>(doc: &'a Value, pr: &mut PullRequest) -> Result<Locations<'a>, &'static str> {
    if doc["schema"] != "veryn.diff/0" {
        return Err("expected veryn.diff/0");
    }
    let comparable = doc["comparable"]
        .as_bool()
        .ok_or("expected comparable boolean")?;
    let changed = doc["policy_changed"]
        .as_bool()
        .ok_or("expected policy_changed boolean")?;
    let complete = doc["complete"]
        .as_bool()
        .ok_or("expected complete boolean")?;
    pr.diff = if !comparable {
        "not_comparable"
    } else if changed {
        "policy_changed"
    } else if !complete {
        "incomplete"
    } else {
        "complete"
    };
    let mut locations = Locations::new();
    for entry in doc["entries"].as_array().ok_or("expected entries array")? {
        let class = entry["class"].as_str().ok_or("expected entry class")?;
        if !matches!(
            class,
            "removed" | "added" | "lost" | "gained" | "new_unknown" | "changed" | "unchanged"
        ) {
            return Err("unknown entry class");
        }
        let id = entry["id"].as_str().ok_or("expected entry id")?;
        let attention = entry["attention"]
            .as_bool()
            .ok_or("expected attention boolean")?;
        if crate::diff::stale_candidate(entry) {
            return Err("outdated attention flag for a changed candidate. Regenerate the diff.");
        }
        let head = entry.get("head").ok_or("expected entry head")?;
        if head.is_null() {
            pr.counts.removed += u64::from(attention);
            continue;
        }
        let at = head["at"].as_str().ok_or("expected head.at string")?;
        let (path, line) = location(at).ok_or("expected path:line:column in head.at")?;
        if attention {
            locations
                .entry(path)
                .or_default()
                .entry(line)
                .or_default()
                .push(pr.entries.len());
            pr.entries.push(Finding {
                id: id.into(),
                class: class.into(),
                at: at.into(),
                matched_comments: 0,
            });
            pr.counts.findings += 1;
        }
    }
    Ok(locations)
}

fn comments(
    doc: &Value,
    bot: &str,
    locations: &Locations<'_>,
    pr: &mut PullRequest,
) -> Result<(), &'static str> {
    for item in doc.as_array().ok_or("expected an array of comments")? {
        let path = item["path"].as_str().ok_or("expected comment path")?;
        let line = optional_line(&item["line"])?;
        let start = optional_line(&item["start_line"])?;
        let side = &item["side"];
        let user = &item["user"];
        if !side.is_null() && !side.is_string() {
            return Err("expected comment side string or null");
        }
        if !user.is_null() && !user.is_object() {
            return Err("expected comment user object or null");
        }
        let login = &user["login"];
        if !login.is_null() && !login.is_string() {
            return Err("expected comment login string or null");
        }
        if login.as_str() != Some(bot) {
            pr.counts.other_comments += 1;
            continue;
        }
        pr.counts.bot_comments += 1;
        let file = locations.get(path);
        pr.counts.shared_path |= file.is_some();
        let Some(end) = line.filter(|_| side != "LEFT") else {
            pr.counts.unplaced += 1;
            continue;
        };
        let Some(lines) = file else {
            continue;
        };
        let start = start.unwrap_or(end);
        let mut matched = false;
        for (_, indices) in lines.range(start.min(end)..=start.max(end)) {
            for &index in indices {
                let finding = &mut pr.entries[index];
                if finding.matched_comments == 0 {
                    pr.counts.findings_both += 1;
                }
                finding.matched_comments += 1;
                matched = true;
            }
        }
        if matched {
            pr.counts.comments_both += 1;
        } else {
            pr.counts.bot_only_same_file += 1;
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn tally<'a>(dir: &Path, bot: &'a str) -> Result<Report<'a>, String> {
    let io_error = |e| format!("{}: {e}", dir.display());
    let mut names = Vec::new();
    for item in fs::read_dir(dir).map_err(io_error)? {
        let item = item.map_err(io_error)?;
        let name = item.file_name();
        if name.as_encoded_bytes().starts_with(b".")
            || !fs::metadata(item.path()).map_err(io_error)?.is_dir()
        {
            continue;
        }
        let name = name
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .ok_or_else(|| format!("invalid pull request name {name:?}"))?;
        names.push(name.to_owned());
    }
    if names.is_empty() {
        return Err(format!("no pull request directories in {}", dir.display()));
    }
    names.sort();
    let mut total = Total::default();
    let mut prs = Vec::new();
    for name in names {
        let path = dir.join(&name);
        let mut pr = PullRequest {
            name,
            diff: "",
            counts: Counts::default(),
            entries: Vec::new(),
        };
        let diff = load(&path.join("veryn-diff.json"))?;
        let locations =
            findings(&diff, &mut pr).map_err(|e| format!("{}/veryn-diff.json: {e}", pr.name))?;
        let export = load(&path.join("bot-comments.json"))?;
        comments(&export, bot, &locations, &mut pr)
            .map_err(|e| format!("{}/bot-comments.json: {e}", pr.name))?;
        total.prs += 1;
        total.incomplete_diffs += u64::from(pr.diff != "complete");
        total.counts.add(&pr.counts);
        prs.push(pr);
    }
    Ok(Report { bot, prs, total })
}
