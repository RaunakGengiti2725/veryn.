//! Read Git objects without a checkout, content filters or archive attributes.
//! The index and working files are separate inputs even for partially staged edits.
use super::guard;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Component, Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Arc,
};
use veryn_core::id::ContentDigest;

type Result<T> = std::result::Result<T, String>;

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(root)
        .args(["-c", "core.fsmonitor=false"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0");
    c
}

pub(super) fn read(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(root)
        .args(args)
        .output()
        .map_err(|_| "could not run git")?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed; check the repository and ref",
            args[0]
        ));
    }
    Ok(out.stdout)
}

fn text(data: &[u8]) -> Result<&str> {
    std::str::from_utf8(data).map_err(|_| "Git reported a non-UTF-8 path".into())
}

fn path(data: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    let p = {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(data))
    };
    #[cfg(not(unix))]
    let p = Path::new(text(data)?);
    if p.as_os_str().is_empty() || !p.components().all(|c|matches!(c,Component::Normal(name) if !name.eq_ignore_ascii_case(std::ffi::OsStr::new(".git")))) {
        return Err("invalid repository path".into());
    }
    Ok(p.into())
}

#[derive(Clone, PartialEq)]
pub(super) enum File {
    Bytes(Arc<[u8]>),
    Link(Vec<u8>),
    Unreadable(Option<String>),
    Guarded(&'static str, Option<ContentDigest>),
}
pub(super) type Files = BTreeMap<PathBuf, File>;

pub(super) struct Pair {
    pub base: Files,
    pub head: Files,
    pub label: String,
    pub commit: Option<String>,
    pub head_commit: Option<String>,
    pub git_directory: bool,
    pub guards: Vec<serde_json::Value>,
    pub folders: bool,
    pub changes: Option<BTreeMap<PathBuf, String>>,
}

impl Pair {
    fn guard(&mut self, attrs: &guard::Attributes) {
        guard::apply(&mut self.base, "base", attrs, &mut self.guards);
        guard::apply(&mut self.head, "head", attrs, &mut self.guards);
    }

    pub fn skipped(&self) -> u64 {
        self.base
            .iter()
            .chain(&self.head)
            .filter(|(name, f)| !matches!(f, File::Bytes(_)) || invalid(name))
            .count() as u64
    }
}

// Never expose environment files in the overlay or histogram inputs.
pub(super) fn exportable(name: &Path) -> bool {
    !invalid(name)
        && !name.iter().any(|part| {
            part.as_encoded_bytes()
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b".env"))
        })
}

fn invalid(name: &Path) -> bool {
    name.to_str().is_none() || name.as_os_str().as_encoded_bytes().contains(&b'\\')
}

fn local_file(root: &Path, name: &Path) -> Option<File> {
    let mut p = root.to_owned();
    for part in name.iter() {
        p.push(part);
        match p.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Ok(m) if m.is_dir() => continue,
            Ok(m) if m.is_symlink() && p == root.join(name) => {
                if let Ok(target) = fs::read_link(&p) {
                    return Some(File::Link(target.as_os_str().as_encoded_bytes().to_vec()));
                }
                break;
            }
            Ok(m) if m.is_file() && p == root.join(name) => {
                if m.len() > guard::MAX_BYTES as u64 {
                    return Some(File::Guarded("too_large", None));
                }
                if let Ok(bytes) = fs::read(&p) {
                    return Some(File::Bytes(bytes.into()));
                }
                break;
            }
            _ => break,
        }
    }
    Some(File::Unreadable(None))
}

pub(super) fn directories(base: &Path, head: &Path) -> Result<Pair> {
    fn files(root: &Path) -> io::Result<Files> {
        let mut files = Files::new();
        let mut dirs = vec![PathBuf::new()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(root.join(&dir))? {
                let entry = entry?;
                if entry.file_name() == ".git" {
                    continue;
                }
                let path = dir.join(entry.file_name());
                if entry.file_type()?.is_dir() {
                    dirs.push(path);
                } else {
                    files.insert(
                        path.clone(),
                        local_file(root, &path).unwrap_or(File::Unreadable(None)),
                    );
                }
            }
        }
        Ok(files)
    }
    let read = |root| files(root).map_err(|_| "cannot read comparison directory".to_owned());
    let mut pair = Pair {
        base: read(base)?,
        head: read(head)?,
        label: "base".into(),
        commit: None,
        head_commit: None,
        git_directory: false,
        guards: vec![],
        folders: true,
        changes: None,
    };
    pair.guard(&guard::Attributes::new());
    Ok(pair)
}

struct Object {
    mode: String,
    id: String,
}
type Listing = BTreeMap<PathBuf, Object>;

fn listing(bytes: &[u8], index: bool) -> Result<Listing> {
    let mut tree = Listing::new();
    for row in bytes.split(|&c| c == 0).filter(|x| !x.is_empty()) {
        let tab = row
            .iter()
            .position(|&c| c == b'\t')
            .ok_or("invalid Git listing")?;
        let fields: Vec<_> = text(&row[..tab])?.split_whitespace().collect();
        let [mode, a, b] = fields.as_slice() else {
            return Err("invalid Git entry".into());
        };
        if index && *b != "0" {
            return Err("unmerged index; resolve conflicts before checking".into());
        }
        let id = if index { a } else { b };
        tree.insert(
            path(&row[tab + 1..])?,
            Object {
                mode: mode.to_string(),
                id: id.to_string(),
            },
        );
    }
    Ok(tree)
}

fn blob(input: &mut impl Write, output: &mut impl BufRead, obj: &Object) -> io::Result<File> {
    let id = &obj.id;
    if obj.mode == "160000" {
        return Ok(File::Guarded(
            "submodule",
            Some(ContentDigest::of_bytes(id.as_bytes())),
        ));
    }
    writeln!(input, "{id}")?;
    let mut header = String::new();
    output.read_line(&mut header)?;
    if header == format!("{id} missing\n") {
        return Ok(File::Unreadable(Some(id.clone())));
    }
    let size = header
        .trim_end()
        .strip_prefix(&format!("{id} blob "))
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or_else(|| io::Error::other("invalid object header"))?;
    if size > guard::MAX_BYTES {
        let len = size as u64 + 1;
        if io::copy(&mut std::io::Read::take(output, len), &mut io::sink())? != len {
            return Err(io::Error::other("short object"));
        }
        return Ok(File::Guarded(
            "too_large",
            Some(ContentDigest::of_bytes(id.as_bytes())),
        ));
    }
    let mut data = vec![0; size];
    output.read_exact(&mut data)?;
    let mut end = [0];
    output.read_exact(&mut end)?;
    if end != *b"\n" {
        return Err(io::Error::other("incomplete object"));
    }
    Ok(if obj.mode == "120000" {
        File::Link(data)
    } else {
        File::Bytes(data.into())
    })
}

struct Batch {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    seen: BTreeMap<(String, String), File>,
}

impl Batch {
    fn open(root: &Path) -> Result<Self> {
        let mut process = git(root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "cannot start git cat-file")?;
        let input = process.stdin.take().ok_or("cannot write object requests")?;
        let output = BufReader::new(process.stdout.take().ok_or("cannot read objects")?);
        Ok(Self {
            process,
            seen: BTreeMap::new(),
            input,
            output,
        })
    }
    fn objects(&mut self, tree: Listing) -> Result<Files> {
        tree.into_iter()
            .map(|(name, obj)| {
                // Only immutable Git objects can be reused. A clean index
                // alone cannot establish the contents of a working file.
                let key = (obj.mode.clone(), obj.id.clone());
                if let Some(file) = self.seen.get(&key) {
                    return Ok((name, file.clone()));
                }
                let file = blob(&mut self.input, &mut self.output, &obj)?;
                self.seen.insert(key, file.clone());
                Ok((name, file))
            })
            .collect::<io::Result<Files>>()
            .map_err(|_| "invalid Git object stream".into())
    }
    fn close(mut self) -> Result<()> {
        drop(self.input);
        drop(self.output);
        if self.process.wait().is_ok_and(|s| s.success()) {
            Ok(())
        } else {
            Err("git cat-file failed".into())
        }
    }
}

fn committed(
    root: &Path,
    reference: &str,
    batch: &mut Batch,
) -> Result<(Files, Option<String>, String)> {
    // Resolve once. Both the listing and the reported commit use that object.
    let raw = read(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{}}"),
        ],
    )?;
    let id = text(&raw)?.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid object id".into());
    }
    let commit = (read(root, &["cat-file", "-t", id])? == b"commit\n").then(|| id.to_owned());
    let tree = listing(&read(root, &["ls-tree", "-rz", id])?, false)?;
    Ok((batch.objects(tree)?, commit, id.to_owned()))
}

fn index(root: &Path) -> Result<Listing> {
    listing(&read(root, &["ls-files", "--stage", "-z"])?, true)
}

fn local(root: &Path) -> Result<Files> {
    let index = index(root)?;
    // With symlink support disabled, Git writes the target into a regular
    // file. Only the tracked link mode permits interpreting bytes this way.
    let placeholders = index.values().any(|obj| obj.mode == "120000")
        && read(
            root,
            &[
                "config",
                "--bool",
                "--default=true",
                "--get",
                "core.symlinks",
            ],
        )? == b"false\n";
    let others = read(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let names = others
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(path);
    let paths = index
        .keys()
        .cloned()
        .map(Ok)
        .chain(names)
        .collect::<Result<Vec<_>>>()?;
    let mut files = working_files(root, &paths)?;
    if placeholders {
        for (name, obj) in index {
            if obj.mode == "120000"
                && let Some(item) = files.get_mut(&name)
                && let File::Bytes(bytes) = item
            {
                *item = File::Link(bytes.to_vec());
            }
        }
    }
    Ok(files)
}

// A status bit can hide an edit. Read the working bytes even for paths
// marked assume-unchanged, with bounded concurrency and sorted results.
fn working_files(root: &Path, paths: &[PathBuf]) -> Result<Files> {
    let read = |names: &[PathBuf]| {
        names
            .iter()
            .filter_map(|name| local_file(root, name).map(|file| (name.clone(), file)))
            .collect::<Files>()
    };
    if paths.len() < 128 {
        return Ok(read(paths));
    }
    std::thread::scope(|scope| {
        let handles = paths
            .chunks(paths.len().div_ceil(8))
            .map(|chunk| scope.spawn(move || read(chunk)))
            .collect::<Vec<_>>();
        let mut files = Files::new();
        for handle in handles {
            files.extend(handle.join().map_err(|_| "working file reader stopped")?);
        }
        Ok(files)
    })
}

fn default_base(root: &Path) -> Result<Option<String>> {
    // A feature branch's upstream can contain the very regression being
    // reviewed, even when it is a few commits behind HEAD.
    let defaults = [
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/heads/main",
        "refs/heads/master",
    ];
    for name in defaults {
        let status = git(root)
            .args(["show-ref", "--verify", "--quiet", name])
            .status()
            .map_err(|_| "could not run git")?;
        match status.code() {
            Some(0) => return Ok(Some(name.to_owned())),
            Some(1) => continue,
            _ => return Err("could not verify comparison base".into()),
        }
    }
    Ok(None)
}

// None means the snapshots matched HEAD and no comparison ref was available.
pub(super) fn prepare(
    dir: &Path,
    reference: Option<&str>,
    staged: bool,
    merge_base: bool,
) -> Result<Option<Pair>> {
    let Ok(raw) = read(Path::new("."), &["rev-parse", "--show-toplevel"]) else {
        if staged {
            return Err("staging requires Git".into());
        }
        let empty = dir.join("empty");
        fs::create_dir(&empty).map_err(|_| "cannot prepare folder comparison")?;
        let base = reference.map_or(empty.as_path(), Path::new);
        if !base.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("invalid base folder".into());
        }
        let pair = directories(base, Path::new("."))?;
        return Ok(Some(pair));
    };
    let root = Path::new(text(&raw)?.strip_suffix('\n').ok_or("invalid Git root")?);
    let mut label = reference.unwrap_or("HEAD").to_owned();
    let mut batch = Batch::open(root)?;
    let result = (|| -> Result<_> {
        let start = std::time::Instant::now();
        let ((mut base, mut commit, mut id), head) = std::thread::scope(|scope| {
            // Working files do not need the Git object pipe. Only staged
            // comparisons share it, so the two snapshots can overlap.
            let working = (!staged).then(|| {
                scope.spawn(|| {
                    let files = local(root);
                    super::phase("local", start);
                    files
                })
            });
            let base = committed(root, &label, &mut batch)?;
            super::phase("objects", start);
            let head = match working {
                Some(task) => task.join().map_err(|_| "working snapshot stopped")??,
                None => batch.objects(index(root)?)?,
            };
            Ok::<_, String>((base, head))
        })?;
        let mut head_commit = None;
        if reference.is_none()
            && !staged
            && base == head
            && !head.values().any(|v| matches!(v, File::Unreadable(_)))
        {
            head_commit = commit.clone();
            let Some(name) = default_base(root)? else {
                return Ok(None);
            };
            label = name
                .strip_prefix("refs/remotes/")
                .or_else(|| name.strip_prefix("refs/heads/"))
                .unwrap_or(&name)
                .to_owned();
            if merge_base {
                // Pin both tips once. An unrelated history, a shallow boundary or
                // competing common ancestors cannot establish a unique baseline.
                let tip = read(root, &["rev-parse", "--verify", "--end-of-options", &name])?;
                let tip = text(&tip)?.trim();
                let Ok(raw) = read(root, &["merge-base", "--all", &id, tip]) else {
                    return Ok(None);
                };
                let common = text(&raw)?.trim();
                if common.is_empty() || !common.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Ok(None);
                }
                if common != tip {
                    head_commit = None;
                    label = format!("common ancestor with {label}");
                }
                (base, commit, id) = committed(root, common, &mut batch)?;
            } else {
                (base, commit, id) = committed(root, &name, &mut batch)?;
            }
        }
        Ok(Some((base, commit, id, head, head_commit)))
    })();
    let status = batch.close();
    let Some((base, commit, id, mut head, head_commit)) = result? else {
        status?;
        return Ok(None);
    };
    status?;
    for (name, file) in &mut head {
        if let File::Bytes(bytes) = file
            && let Some(File::Bytes(old)) = base.get(name)
            && bytes == old
        {
            *bytes = Arc::clone(old);
        }
    }
    let mut pair = Pair {
        guards: vec![],
        folders: false,
        changes: changes(root, &id, staged),
        base,
        head,
        label,
        commit,
        head_commit,
        git_directory: root
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir()),
    };
    let attrs = attributes(root, &pair, staged)?;
    pair.guard(&attrs);
    Ok(Some(pair))
}

fn attributes(root: &Path, pair: &Pair, staged: bool) -> Result<guard::Attributes> {
    let mut cmd = git(root);
    cmd.args(["check-attr", "-z", "--stdin"]);
    if staged {
        cmd.arg("--cached");
    }
    let mut child = cmd
        .args(["linguist-generated", "linguist-vendored"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start git check-attr")?;
    let mut input = child.stdin.take().unwrap();
    let out = std::thread::scope(|s| {
        let task = s.spawn(move || -> io::Result<()> {
            for name in pair
                .base
                .keys()
                .chain(pair.head.keys().filter(|k| !pair.base.contains_key(*k)))
            {
                input.write_all(name.as_os_str().as_encoded_bytes())?;
                input.write_all(&[0])?;
            }
            Ok(())
        });
        let output = child.wait_with_output()?;
        task.join()
            .map_err(|_| io::Error::other("attribute input failed"))??;
        Ok::<_, io::Error>(output)
    })
    .map_err(|_| "cannot read Git attributes")?;
    if !out.status.success() {
        return Err("git check-attr failed".into());
    }
    let mut attrs = guard::Attributes::new();
    let mut fields = out.stdout.split(|b| *b == 0);
    while let Some(name) = fields.next().filter(|n| !n.is_empty()) {
        let key = fields.next().ok_or("missing attribute name")?;
        let value = fields.next().ok_or("missing attribute value")?;
        if !matches!(value, b"unspecified" | b"unset" | b"false" | b"0") {
            attrs.insert(
                path(name)?,
                if key == b"linguist-generated" {
                    "generated"
                } else {
                    "vendored"
                },
            );
        }
    }
    Ok(attrs)
}

// Git knows the index and exact renames. The graph additionally sees untracked
// files, unreadable entries, and ambiguous renames that Git paired arbitrarily.
fn changes(root: &Path, id: &str, staged: bool) -> Option<BTreeMap<PathBuf, String>> {
    let mut cmd = git(root);
    cmd.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        "-z",
        "--name-status",
        "-M100%",
    ]);
    if staged {
        cmd.arg("--staged");
    }
    let out = cmd.arg(id).arg("--").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let mut fields = out.stdout.split(|&c| c == 0);
    let mut changed = BTreeMap::new();
    while let Some(code) = fields.next().filter(|s| !s.is_empty()) {
        let first = path(fields.next()?).ok()?;
        let name = if code.starts_with(b"R") || code.starts_with(b"C") {
            path(fields.next()?).ok()?
        } else {
            first
        };
        changed.insert(name, text(code).ok()?.to_owned());
    }
    Some(changed)
}

// Read the already captured bytes. A second look at the working directory
// could show later edits or invoke a local content filter.
pub(super) fn hunks(
    dir: &Path,
    pair: &Pair,
    graph: &mut serde_json::Value,
    deadline: Option<std::time::Instant>,
) {
    if pair.folders {
        return;
    }
    let Some(nodes) = graph["nodes"].as_array_mut() else {
        return;
    };
    // Finish histogram cleanup inside the analysis budget, before overlays.
    let scratch = super::Temp(dir.join("hunks"));
    for node in nodes {
        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
            break;
        }
        if node["change"] != "modified"
            || node["hunks_state"] != "complete"
            || node["language"].is_null()
        {
            continue;
        }
        let Some(path) = node["path"].as_str().map(PathBuf::from) else {
            continue;
        };
        let name = path.as_path();
        let (Some(File::Bytes(old)), Some(File::Bytes(new))) =
            (pair.base.get(name), pair.head.get(name))
        else {
            continue;
        };
        if !exportable(name) {
            continue;
        }
        // Only the two files needed for this hunk are written. The graph
        // already has a bounded diff if the histogram cannot be produced.
        let write = |side: &str, bytes: &[u8]| -> io::Result<()> {
            let dst = scratch.0.join(side).join(name);
            fs::create_dir_all(dst.parent().unwrap())?;
            fs::File::create_new(dst)?.write_all(bytes)
        };
        if write("base", old).is_err() || write("head", new).is_err() {
            continue;
        }
        let output = git(&scratch.0)
            .args([
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--histogram",
                "-U3",
                "--",
            ])
            .arg(Path::new("base").join(name))
            .arg(Path::new("head").join(name))
            .output();
        if let Ok(out) = output
            && out.status.code() == Some(1)
            && let Some(hunks) = histogram(&out.stdout)
        {
            node["hunks"] = serde_json::Value::Array(hunks);
        }
    }
}

fn histogram(bytes: &[u8]) -> Option<Vec<serde_json::Value>> {
    fn range(s: &str) -> Option<(u32, u32)> {
        let (start, len) = s.split_once(',').unwrap_or((s, "1"));
        Some((start.parse().ok()?, len.parse().ok()?))
    }
    let mut result = Vec::<serde_json::Value>::new();
    let mut count = 0;
    for line in std::str::from_utf8(bytes).ok()?.split_terminator('\n') {
        if let Some(header) = line.strip_prefix("@@ -") {
            let (old, rest) = header.split_once(" +")?;
            let (new, _) = rest.split_once(" @@")?;
            let (a, n) = range(old)?;
            let (b, m) = range(new)?;
            result.push(serde_json::json!({"base_start":a,"base_lines":n,"head_start":b,"head_lines":m,"lines":[]}));
        } else if let Some(hunk) = result.last_mut() {
            count += 1;
            if count > 400 || !line.starts_with(['+', '-', ' ', '\\']) {
                return None;
            }
            hunk["lines"].as_array_mut()?.push(line.into());
        }
    }
    (!result.is_empty()).then_some(result)
}
