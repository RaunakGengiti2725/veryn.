//! Read Git objects without a checkout, content filters or archive attributes.
//! The index and working files are separate inputs even for partially staged edits.
mod settle;

use super::guard;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Component, Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Arc,
};
use veryn_core::{id::ContentDigest, snapshot::CapturedPath};

type Result<T> = std::result::Result<T, String>;

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(root)
        .args(["-c", "core.fsmonitor=false"])
        // With a replace ref an object id would stand for other content.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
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

/// Runs a command that reads a list. A second thread writes it, because the
/// answers can fill their pipe before the list has ended.
fn feed(command: &mut Command, list: impl Iterator<Item = Vec<u8>> + Send) -> io::Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let out = std::thread::scope(|s| {
        let task = s.spawn(move || -> io::Result<()> {
            for line in list {
                input.write_all(&line)?;
            }
            Ok(())
        });
        let output = child.wait_with_output()?;
        task.join()
            .map_err(|_| io::Error::other("the list was not written"))??;
        Ok::<_, io::Error>(output)
    })?;
    if !out.status.success() {
        return Err(io::Error::other("the command failed"));
    }
    Ok(out.stdout)
}

/// The filter programs of every configuration scope, all switched off. A filter
/// is any command that a project or a home directory names, and most Git calls
/// that look at a working file would run it.
#[derive(Default)]
pub(super) struct Filters {
    off: Vec<OsString>,
    // Drivers with a program for the direction from the disk to the object.
    programs: BTreeSet<Vec<u8>>,
}

impl Filters {
    fn read(root: &Path) -> Result<Self> {
        let out = git(root)
            .args(["config", "-z", "--get-regexp", r"^filter\."])
            .output()
            .map_err(|_| "could not run git")?;
        match (out.status.code(), out.stdout.is_empty()) {
            (Some(0), false) => Self::parse(&out.stdout),
            // No scope configures a filter.
            (Some(1), true) => Ok(Self::default()),
            _ => Err("cannot read the Git configuration".into()),
        }
    }

    fn parse(entries: &[u8]) -> Result<Self> {
        let mut drivers = BTreeMap::<&[u8], [bool; 2]>::new();
        for entry in entries.split(|&b| b == 0) {
            let mut lines = entry.splitn(2, |&b| b == b'\n');
            let key = lines.next().unwrap_or_default();
            let value = lines.next().unwrap_or_default();
            // A key without a driver name configures nothing.
            let Some(rest) = key.strip_prefix(b"filter.") else {
                continue;
            };
            let Some(dot) = rest.iter().rposition(|&b| b == b'.') else {
                continue;
            };
            let programs = drivers.entry(&rest[..dot]).or_default();
            // The last value counts, and an empty one names no program.
            match &rest[dot + 1..] {
                b"clean" => programs[0] = !value.is_empty(),
                b"process" => programs[1] = !value.is_empty(),
                _ => {}
            }
        }
        let mut filters = Self::default();
        for (name, programs) in drivers {
            for (key, value, variable) in [
                ("clean", "", "VERYN_FILTER_OFF"),
                ("smudge", "", "VERYN_FILTER_OFF"),
                ("process", "", "VERYN_FILTER_OFF"),
                ("required", "false", "VERYN_FILTER_OPTIONAL"),
            ] {
                let mut setting = OsString::from("filter.");
                setting.push(os(name)?);
                setting.push(format!(".{key}="));
                if name.contains(&b'=') {
                    // -c would end the name at its first equals sign.
                    let mut option = OsString::from("--config-env=");
                    option.push(setting);
                    option.push(variable);
                    filters.off.push(option);
                } else {
                    setting.push(value);
                    filters.off.extend(["-c".into(), setting]);
                }
            }
            if programs.contains(&true) {
                filters.programs.insert(name.to_vec());
            }
        }
        Ok(filters)
    }

    /// Every call that looks at a working file starts here. An edit can keep the
    /// size and the time of a file, so the change time has to count, whatever
    /// the configuration says.
    fn git(&self, root: &Path) -> Command {
        let mut command = git(root);
        command
            .args(["-c", "core.trustctime=true", "-c", "core.checkStat=default"])
            .args(&self.off)
            .env("VERYN_FILTER_OFF", "")
            .env("VERYN_FILTER_OPTIONAL", "false");
        command
    }
}

fn text(data: &[u8]) -> Result<&str> {
    std::str::from_utf8(data).map_err(|_| "Git reported a non-UTF-8 path".into())
}

fn os(data: &[u8]) -> Result<&OsStr> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(OsStr::from_bytes(data))
    }
    #[cfg(not(unix))]
    text(data).map(OsStr::new)
}

fn path(data: &[u8]) -> Result<PathBuf> {
    let p = Path::new(os(data)?);
    if p.as_os_str().is_empty() || !p.components().all(|c|matches!(c,Component::Normal(name) if !name.eq_ignore_ascii_case(OsStr::new(".git")))) {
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
    /// Present when the automatic base leaves no commit of HEAD to check.
    pub empty_comparison_has_parent: Option<bool>,
    pub git_directory: bool,
    pub guards: Vec<serde_json::Value>,
    pub folders: bool,
    pub changes: Option<BTreeMap<PathBuf, String>>,
}

/// The reason in `guards` for a working file of which nobody knows whether it
/// still holds what Git recorded.
const OPEN: &str = "not_compared";

impl Pair {
    fn guard(&mut self, attrs: &guard::Attributes) {
        guard::apply(&mut self.base, "base", attrs, &mut self.guards);
        guard::apply(&mut self.head, "head", attrs, &mut self.guards);
    }

    fn guard_open(&mut self, open: &BTreeSet<PathBuf>) {
        self.guards.extend(open.iter().map(|path| {
            let name = CapturedPath::from_bytes(path.as_os_str().as_encoded_bytes());
            serde_json::json!({"side":"head","path":name.as_str(),"reason":OPEN})
        }));
    }

    pub fn skipped(&self) -> u64 {
        let unread = |name: &Path, f: &File| !matches!(f, File::Bytes(_)) || invalid(name);
        let sides = self.base.iter().chain(&self.head);
        // An open file with readable bytes is on neither side of that count.
        let open = self.guards.iter().filter(|row| {
            let name = Path::new(row["path"].as_str().unwrap_or_default());
            row["reason"] == OPEN && self.head.get(name).is_some_and(|f| !unread(name, f))
        });
        (sides.filter(|(name, f)| unread(name, f)).count() + open.count()) as u64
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
        empty_comparison_has_parent: None,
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
    // The tag of `git ls-files -v`, a blank for an object of a tree.
    tag: u8,
}

impl Object {
    fn submodule(&self) -> bool {
        self.mode == "160000"
    }
    /// Left out by a sparse checkout.
    fn sparse(&self) -> bool {
        self.tag.eq_ignore_ascii_case(&b'S')
    }
    /// Git was told not to look at the working file.
    fn unwatched(&self) -> bool {
        self.tag != b'H'
    }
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
        let (tag, mode, id) = match (index, fields.as_slice()) {
            (true, [_, _, _, stage]) if *stage != "0" => {
                return Err("unmerged index; resolve conflicts before checking".into());
            }
            (true, [tag, mode, id, _]) => (tag.as_bytes()[0], mode, id),
            (false, [mode, _, id]) => (b' ', mode, id),
            _ => return Err("invalid Git entry".into()),
        };
        tree.insert(
            path(&row[tab + 1..])?,
            Object {
                mode: mode.to_string(),
                id: id.to_string(),
                tag,
            },
        );
    }
    Ok(tree)
}

/// Known by its object id, not by content that nobody reads.
fn unread(reason: &'static str, id: &str) -> File {
    File::Guarded(reason, Some(ContentDigest::of_bytes(id.as_bytes())))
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
    fn objects(&mut self, tree: &Listing) -> Result<Files> {
        tree.iter()
            .map(|(name, obj)| Ok((name.clone(), self.object(obj)?)))
            .collect()
    }
    fn object(&mut self, obj: &Object) -> Result<File> {
        // Only immutable Git objects can be reused. A clean index
        // alone cannot establish the contents of a working file.
        let key = (obj.mode.clone(), obj.id.clone());
        if let Some(file) = self.seen.get(&key) {
            return Ok(file.clone());
        }
        let file = blob(&mut self.input, &mut self.output, obj)
            .map_err(|_| "invalid Git object stream")?;
        self.seen.insert(key, file.clone());
        Ok(file)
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

/// The files of a tree, its commit and its id.
type Snapshot = (Files, Option<String>, String);

fn committed(root: &Path, reference: &str, batch: &mut Batch) -> Result<(Listing, Snapshot)> {
    // Resolve once. Both the listing and the reported commit use that object.
    let raw = read(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{}}"),
        ],
    )
    .map_err(|error| match reference {
        "HEAD" => without_commit(root).into(),
        _ => error,
    })?;
    let id = text(&raw)?.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid object id".into());
    }
    let commit = (read(root, &["cat-file", "-t", id])? == b"commit\n").then(|| id.to_owned());
    let tree = listing(&read(root, &["ls-tree", "-rz", id])?, false)?;
    let files = batch.objects(&tree)?;
    Ok((tree, (files, commit, id.to_owned())))
}

/// HEAD could not be resolved. A branch without a commit is no damage: it has
/// a name, and no ref of that name exists, not even a broken one.
fn without_commit(root: &Path) -> &'static str {
    let unborn = || {
        let branch = read(root, &["symbolic-ref", "--quiet", "HEAD"]).ok()?;
        let branch = text(&branch).ok()?.trim_end();
        let refs = git(root)
            .args(["for-each-ref", "--format=%(refname)", branch])
            .output()
            .ok()?;
        let listed = text(&refs.stdout).ok()?.lines().any(|name| name == branch);
        Some(refs.status.success() && refs.stderr.is_empty() && !listed)
    };
    if unborn() == Some(true) {
        "no commit yet"
    } else {
        "HEAD does not name a readable commit; git fsck shows the damage"
    }
}

fn index(root: &Path) -> Result<Listing> {
    listing(&read(root, &["ls-files", "-v", "--stage", "-z"])?, true)
}

fn local(root: &Path) -> Result<(Listing, Files)> {
    // One question. Between two of them a `git add` or a `git rm --cached` could
    // move a new file from one answer to the other, and then neither names it.
    let rows = read(
        root,
        &[
            "ls-files",
            "-v",
            "--stage",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )?;
    // Only an untracked file has this tag, and its name can hold a tab.
    let (others, tracked): (Vec<_>, Vec<_>) = rows
        .split(|&b| b == 0)
        .partition(|row| row.starts_with(b"? "));
    let index = listing(&tracked.join(&0), true)?;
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
    let names = others.into_iter().map(|row| path(&row[2..]));
    let paths = index
        .keys()
        .cloned()
        .map(Ok)
        .chain(names)
        .collect::<Result<Vec<_>>>()?;
    let mut files = working_files(root, &paths)?;
    if placeholders {
        for (name, obj) in &index {
            if obj.mode == "120000"
                && let Some(item) = files.get_mut(name)
                && let File::Bytes(bytes) = item
            {
                *item = File::Link(bytes.to_vec());
            }
        }
    }
    Ok((index, files))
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

fn toplevel() -> Result<Vec<u8>> {
    let out = git(Path::new("."))
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => "Git is not installed or not on the PATH",
            _ => "could not run git",
        })?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    // Git names this setting in every language when another user is the owner.
    let owner = b"safe.directory";
    Err(if out.stderr.windows(owner.len()).any(|w| w == owner) {
        "Git refuses this repository because another user owns it; git status shows how to allow it"
    } else {
        "Git cannot read this repository; git status shows the reason"
    }
    .into())
}

/// Is there a `.git` here or above, as far up as Git itself would look?
fn repository_above() -> bool {
    let Ok(here) = std::env::current_dir().and_then(|dir| dir.canonicalize()) else {
        return false;
    };
    let ceilings = std::env::var_os("GIT_CEILING_DIRECTORIES").map_or(vec![], |list| {
        std::env::split_paths(&list)
            .filter_map(|dir| dir.canonicalize().ok())
            .collect()
    });
    here.ancestors()
        .enumerate()
        .take_while(|(up, dir)| *up == 0 || !ceilings.iter().any(|c| c == dir))
        .any(|(_, dir)| dir.join(".git").symlink_metadata().is_ok())
}

// A difference in an open path is no edit that anybody could name. It must not
// keep HEAD as the base, because that would hide the commits of the branch.
fn edited(base: &Files, head: &Files, open: &BTreeSet<PathBuf>) -> bool {
    base != head
        && base
            .keys()
            .chain(head.keys())
            .any(|name| base.get(name) != head.get(name) && !open.contains(name))
}

/// What the commits of a branch are compared with.
struct Fork {
    revision: String,
    label: String,
    /// The branch starts at the tip of the default branch.
    tip: bool,
}

/// None if there is no default branch, or no single commit in common with it.
fn fork(root: &Path, head: &str, merge_base: bool) -> Result<Option<Fork>> {
    let Some(name) = default_base(root)? else {
        return Ok(None);
    };
    let label = name
        .strip_prefix("refs/remotes/")
        .or_else(|| name.strip_prefix("refs/heads/"))
        .unwrap_or(&name)
        .to_owned();
    if !merge_base {
        return Ok(Some(Fork {
            revision: name,
            label,
            tip: true,
        }));
    }
    // Pin both tips once. An unrelated history, a shallow boundary or
    // competing common ancestors cannot establish a unique baseline.
    let tip = read(root, &["rev-parse", "--verify", "--end-of-options", &name])?;
    let tip = text(&tip)?.trim();
    let Ok(raw) = read(root, &["merge-base", "--all", head, tip]) else {
        return Ok(None);
    };
    let common = text(&raw)?.trim();
    if common.is_empty() || !common.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    Ok(Some(Fork {
        revision: common.to_owned(),
        label: if common == tip {
            label
        } else {
            format!("common ancestor with {label}")
        },
        tip: common == tip,
    }))
}

// None means the snapshots matched HEAD and no comparison ref was available.
pub(super) fn prepare(
    dir: &Path,
    reference: Option<&str>,
    staged: bool,
    merge_base: bool,
) -> Result<Option<Pair>> {
    let raw = match toplevel() {
        Ok(raw) => raw,
        // A comparison of folders would hide that the history was not read.
        Err(reason) if repository_above() => return Err(reason),
        Err(_) => {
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
        }
    };
    let root = Path::new(text(&raw)?.strip_suffix('\n').ok_or("invalid Git root")?);
    let mut label = reference.unwrap_or("HEAD").to_owned();
    let mut batch = Batch::open(root)?;
    let result = (|| -> Result<_> {
        let start = std::time::Instant::now();
        let ((mut base, mut commit, mut id), head, open, filters) = std::thread::scope(|scope| {
            // Working files do not need the Git object pipe. Only staged
            // comparisons share it, so the two snapshots can overlap.
            let working = (!staged).then(|| {
                scope.spawn(|| {
                    let files = local(root);
                    super::phase("local", start);
                    files
                })
            });
            let filters = scope.spawn(|| Filters::read(root));
            let (tree, base) = committed(root, &label, &mut batch)?;
            super::phase("objects", start);
            let filters = filters
                .join()
                .map_err(|_| "configuration reader stopped")??;
            let (head, open) = match working {
                Some(task) => {
                    let (index, mut files) =
                        task.join().map_err(|_| "working snapshot stopped")??;
                    let base = settle::Base {
                        files: &base.0,
                        head: (label == "HEAD").then_some(tree),
                    };
                    let open =
                        settle::settle(root, &filters, &mut batch, &index, base, &mut files)?;
                    super::phase("settle", start);
                    (files, open)
                }
                None => (batch.objects(&index(root)?)?, BTreeSet::new()),
            };
            Ok::<_, String>((base, head, open, filters))
        })?;
        let mut head_commit = None;
        let mut implicit_head = None;
        if reference.is_none() && !staged && !edited(&base, &head, &open) {
            match fork(root, &id, merge_base)? {
                Some(fork) => {
                    if open.is_empty() {
                        implicit_head = Some(id.clone());
                    }
                    head_commit = commit.filter(|_| fork.tip && open.is_empty());
                    label = fork.label;
                    (_, (base, commit, id)) = committed(root, &fork.revision, &mut batch)?;
                }
                None if open.is_empty() => return Ok(None),
                // An open path can be an edit. The last commit still shows it.
                None => {}
            }
        }
        Ok(Some((
            base,
            commit,
            id,
            head,
            head_commit,
            implicit_head,
            open,
            filters,
        )))
    })();
    let status = batch.close();
    let Some((base, commit, id, mut head, head_commit, implicit_head, open, filters)) = result?
    else {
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
        changes: None,
        base,
        head,
        label,
        commit,
        head_commit,
        empty_comparison_has_parent: None,
        git_directory: root
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir()),
    };
    pair.changes = changes(root, &id, staged, &filters, (&pair.base, &pair.head), &open);
    if let Some(head) = implicit_head
        && !matches!(
            git(root)
                .args(["merge-base", "--is-ancestor", &head, &id])
                .output()
                .ok()
                .and_then(|o| o.status.code()),
            Some(1)
        )
    {
        // A Git error cannot establish that HEAD has commits of its own.
        // Only Git sees a mode change. Compare modes against the original HEAD,
        // since changes against a newer default tip may belong to that tip.
        let edited = if head == id {
            pair.changes.as_ref().is_some_and(|c| !c.is_empty())
        } else {
            changes(
                root,
                &head,
                false,
                &filters,
                (&pair.head, &pair.head),
                &open,
            )
            .is_some_and(|c| !c.is_empty())
        };
        if !edited {
            let parent = format!("{head}~1^{{commit}}");
            pair.empty_comparison_has_parent = Some(
                read(
                    root,
                    &[
                        "rev-parse",
                        "--verify",
                        "--quiet",
                        "--end-of-options",
                        &parent,
                    ],
                )
                .is_ok(),
            );
        }
    }
    let attrs = attributes(root, &pair, staged)?;
    pair.guard(&attrs);
    pair.guard_open(&open);
    Ok(Some(pair))
}

fn attributes(root: &Path, pair: &Pair, staged: bool) -> Result<guard::Attributes> {
    let added = pair.head.keys().filter(|k| !pair.base.contains_key(*k));
    let names = pair.base.keys().chain(added);
    let rows = check_attr(
        root,
        names,
        &["linguist-generated", "linguist-vendored"],
        staged,
    )?;
    let mut attrs = guard::Attributes::new();
    for (name, key, value) in rows {
        if !matches!(value.as_slice(), b"unset" | b"false" | b"0") {
            attrs.insert(
                name,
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

type Attribute = (PathBuf, Vec<u8>, Vec<u8>);

/// Name, attribute and value of every attribute that is specified.
fn check_attr<'a>(
    root: &Path,
    names: impl Iterator<Item = &'a PathBuf> + Send,
    keys: &[&str],
    cached: bool,
) -> Result<Vec<Attribute>> {
    let mut command = git(root);
    command.args(["check-attr", "-z", "--stdin"]);
    if cached {
        command.arg("--cached");
    }
    let list = names.map(|name| [name.as_os_str().as_encoded_bytes(), &[0]].concat());
    let out = feed(command.args(keys), list).map_err(|_| "cannot read Git attributes")?;
    let mut rows = Vec::new();
    let mut fields = out.split(|b| *b == 0);
    while let Some(name) = fields.next().filter(|n| !n.is_empty()) {
        let key = fields.next().ok_or("missing attribute name")?;
        let value = fields.next().ok_or("missing attribute value")?;
        if value != b"unspecified" {
            rows.push((path(name)?, key.to_vec(), value.to_vec()));
        }
    }
    Ok(rows)
}

// Git knows the index and exact renames. The graph additionally sees untracked
// files, unreadable entries, and ambiguous renames that Git paired arbitrarily.
fn changes(
    root: &Path,
    id: &str,
    staged: bool,
    filters: &Filters,
    (base, head): (&Files, &Files),
    open: &BTreeSet<PathBuf>,
) -> Option<BTreeMap<PathBuf, String>> {
    let mut cmd = filters.git(root);
    if staged {
        cmd.args(["diff", "--staged", "--ignore-submodules=all"]);
    } else {
        // `git diff` would also write the index of the user and start the hook
        // for that. The option beats every setting that hides a submodule.
        cmd.args(["diff-index", "--ignore-submodules=dirty"]);
    }
    cmd.args(["--no-ext-diff", "--no-textconv", "--raw", "-z", "-M100%"]);
    let out = cmd.arg(id).arg("--").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let mut fields = out.stdout.split(|&c| c == 0);
    let mut changed = BTreeMap::new();
    while let Some(row) = fields.next().filter(|s| !s.is_empty()) {
        // :old-mode new-mode old-id new-id status
        let row: Vec<_> = text(row).ok()?.strip_prefix(':')?.split(' ').collect();
        let [old, new, _, _, code] = row.as_slice() else {
            return None;
        };
        let first = path(fields.next()?).ok()?;
        let name = if code.starts_with(['R', 'C']) {
            path(fields.next()?).ok()?
        } else {
            first
        };
        // Git also lists a file with a new time, or with other line ends in the
        // index. The snapshots know the content, and only the row knows the mode.
        let equal = base.get(&name) == head.get(&name);
        if *code == "M" && old == new && equal && !open.contains(&name) {
            continue;
        }
        changed.insert(name, code.to_string());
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
    // Read where the diff runs. A home directory can name filters as well, and
    // so can a repository around the temporary directory.
    let filters = std::cell::OnceCell::new();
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
        let Some(filters) = filters.get_or_init(|| Filters::read(&scratch.0).ok()) else {
            return;
        };
        let output = filters
            .git(&scratch.0)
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
