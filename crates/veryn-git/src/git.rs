//! The only module that starts a process. Everything this crate learns from git comes
//! through [`Git::run`] or [`Git::batch`], so swapping the git backend means replacing
//! this module and the parsers that sit on it (`repo`, `tree`).
//!
//! See the crate docs for why the `git` binary is used and for the fixed environment.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::GitError;

/// Oldest git this crate runs: the first that honours `GIT_NO_LAZY_FETCH`, without
/// which reading an object of a partial clone can start a fetch.
pub(crate) const MINIMUM_VERSION: (u32, u32) = (2, 45);

/// Output bound of commands that print a few short lines.
pub(crate) const SHORT_OUTPUT: u64 = 64 * 1024;

/// Output bound of a recursive tree listing: [`MAX_TREE_ENTRIES`] entries of 128
/// bytes each (64 of fixed fields with a SHA-256 name, and room for a long path). A
/// listing past it is refused, not truncated.
pub(crate) const LISTING_OUTPUT: u64 = 128 * MAX_TREE_ENTRIES;

/// Most entries of the `HEAD` tree that are listed. A tree with more is refused as
/// [`GitError::TreeTooLarge`] as soon as the count is passed, without reading the
/// rest. The count is of work, not time: a few small tree objects that reference each
/// other can name billions of paths, and git would print them all.
pub const MAX_TREE_ENTRIES: u64 = 1_000_000;

#[cfg(windows)]
const EMPTY_CONFIG: &str = "NUL";
#[cfg(not(windows))]
const EMPTY_CONFIG: &str = "/dev/null";

/// The whole environment of every git process, besides the filtered `PATH`.
const ENVIRONMENT: [(&str, &str); 8] = [
    ("LC_ALL", "C"),
    ("GIT_CONFIG_GLOBAL", EMPTY_CONFIG),
    ("GIT_CONFIG_SYSTEM", EMPTY_CONFIG),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// The hooks directory override: a path that holds no hooks. Like [`EMPTY_CONFIG`] it
/// is spelled for the platform.
#[cfg(windows)]
const NO_HOOKS: &str = "core.hooksPath=NUL";
#[cfg(not(windows))]
const NO_HOOKS: &str = "core.hooksPath=/dev/null";

#[cfg(windows)]
const GIT_FILE_NAME: &str = "git.exe";
#[cfg(not(windows))]
const GIT_FILE_NAME: &str = "git";

/// How long a git command that prints a few lines may take. See [`Runtime`].
pub const COMMAND_DEADLINE: Duration = Duration::from_secs(30);

/// How long the recursive tree listing may take. It is the one command whose work
/// grows with the repository.
pub const LISTING_DEADLINE: Duration = Duration::from_secs(600);

/// How long one blob may take to arrive from the batch process.
pub const BLOB_DEADLINE: Duration = Duration::from_secs(30);

/// Where git is looked up and how long it may take.
///
/// **Deadlines.** This is the only place in the crate that consults a clock. A git
/// process is outside this program: a repository can make it block forever (a FIFO in
/// place of a file git reads), and counting work, as analysis budgets do, cannot bound
/// a process that does no work. So each git command, and each blob round-trip, has a
/// wall-clock deadline. Passing it kills and reaps the process and gives
/// [`GitError::Timeout`]. A deadline can only turn a capture into an error; it never
/// selects or changes a result, and no time value reaches any output.
///
/// **Lookup.** `git` is resolved once to an absolute path from the absolute entries of
/// `path`. Relative and empty entries are ignored, as is any entry inside the capture
/// root, because git runs with the root as its working directory and such entries
/// would name programs the repository supplies. The process gets a `PATH` holding
/// only the entries that were kept.
///
/// Hidden: [`Runtime::from_environment`] is what every public entry point uses. Tests
/// build other values to supply a `PATH` without changing the process environment and
/// to shorten the deadlines.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct Runtime {
    /// The `PATH` to resolve git from; `None` when the variable is unset.
    pub path: Option<OsString>,
    /// Deadline of a short command.
    pub command_deadline: Duration,
    /// Deadline of the tree listing.
    pub listing_deadline: Duration,
    /// Deadline of one blob round-trip.
    pub blob_deadline: Duration,
    /// Most tree entries listed; [`MAX_TREE_ENTRIES`] outside tests.
    pub max_tree_entries: u64,
    /// When set, receives the process id of every git process started.
    pub spawned: Option<Arc<Mutex<Vec<u32>>>>,
}

impl Runtime {
    /// The caller's `PATH` and the documented deadlines.
    pub fn from_environment() -> Self {
        Self {
            path: std::env::var_os("PATH"),
            command_deadline: COMMAND_DEADLINE,
            listing_deadline: LISTING_DEADLINE,
            blob_deadline: BLOB_DEADLINE,
            max_tree_entries: MAX_TREE_ENTRIES,
            spawned: None,
        }
    }
}

/// Which limits a command runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// A few short lines: [`SHORT_OUTPUT`] and the command deadline.
    Short,
    /// The tree listing: [`LISTING_OUTPUT`] and the listing deadline.
    Listing,
}

/// Options before the subcommand of every git process. The configuration overrides
/// win over the repository's own configuration.
const GLOBAL_ARGUMENTS: [&str; 10] = [
    "--no-pager",
    "--no-replace-objects",
    "--no-optional-locks",
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "-c",
    NO_HOOKS,
    "-c",
    "protocol.allow=never",
];

/// Runs git in one canonical worktree root.
#[derive(Debug, Clone)]
pub(crate) struct Git {
    root: PathBuf,
    /// The absolute path of the git binary.
    program: PathBuf,
    /// The `PATH` given to git: the absolute entries outside the root.
    path: OsString,
    runtime: Runtime,
}

/// A finished command: its exit code (`None` after a signal) and standard output.
pub(crate) struct Finished {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
}

/// A child process that is killed and reaped when dropped, on every path.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Git {
    /// Resolves git for the canonical `root`.
    pub(crate) fn new(root: PathBuf, runtime: &Runtime) -> Result<Self, GitError> {
        let (program, path) = resolve(&root, runtime.path.as_deref())?;
        Ok(Self {
            root,
            program,
            path,
            runtime: runtime.clone(),
        })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// A git command in the root with the fixed arguments, an environment holding only
    /// [`ENVIRONMENT`] and the filtered `PATH`, and no standard input. Nothing is
    /// inherited, so no variable of the caller (`GIT_DIR`, `GIT_INDEX_FILE`, as a hook
    /// exports them) can point git elsewhere. Standard error is discarded: it is
    /// localized and never parsed.
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .current_dir(&self.root)
            .args(GLOBAL_ARGUMENTS)
            .env_clear()
            .env("PATH", &self.path)
            .envs(ENVIRONMENT)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn spawn(&self, command: &mut Command) -> Result<Reaped, GitError> {
        let child = command.spawn().map_err(unavailable)?;
        if let Some(spawned) = &self.runtime.spawned
            && let Ok(mut spawned) = spawned.lock()
        {
            spawned.push(child.id());
        }
        Ok(Reaped(child))
    }

    /// Runs `git <args>` to the end, whatever its exit code. Output past the bound is
    /// [`GitError::OutputTooLarge`]; a command still running at its deadline is
    /// [`GitError::Timeout`]. Either way the process is killed and reaped.
    pub(crate) fn run(
        &self,
        operation: &'static str,
        args: &[&str],
        bound: Bound,
    ) -> Result<Finished, GitError> {
        match bound {
            Bound::Short => self.run_within(
                operation,
                args,
                Limits {
                    bytes: SHORT_OUTPUT,
                    records: None,
                },
                self.runtime.command_deadline,
            ),
            Bound::Listing => self.run_within(
                operation,
                args,
                Limits {
                    bytes: LISTING_OUTPUT,
                    records: Some(self.runtime.max_tree_entries),
                },
                self.runtime.listing_deadline,
            ),
        }
    }

    fn run_within(
        &self,
        operation: &'static str,
        args: &[&str],
        limits: Limits,
        deadline: Duration,
    ) -> Result<Finished, GitError> {
        // A deadline too far away to represent is no deadline.
        let expires = Instant::now().checked_add(deadline);
        let mut child = self.spawn(self.command().args(args).stdout(Stdio::piped()))?;
        let pipe = child.0.stdout.take().ok_or_else(broken_pipe)?;

        // The read happens on a helper thread so this one can give up at the deadline.
        // Killing the child closes the pipe, which ends the helper; it is not joined,
        // because a process that inherited the pipe could keep it open.
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .spawn(move || {
                let _ = sender.send(read_limited(pipe, limits));
            })
            .map_err(unavailable)?;
        let stdout = match receiver.recv_timeout(deadline) {
            Ok(Ok(stdout)) => stdout?,
            Ok(Err(error)) => return Err(unavailable(error)),
            Err(_) => return Err(GitError::Timeout { operation }),
        };
        // Output has ended; the exit normally follows at once, but a process can close
        // its output and stay, so the deadline still applies.
        loop {
            if let Some(status) = child.0.try_wait().map_err(unavailable)? {
                return Ok(Finished {
                    code: status.code(),
                    stdout,
                });
            }
            if expires.is_some_and(|expires| Instant::now() >= expires) {
                return Err(GitError::Timeout { operation });
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Starts `git cat-file --batch`.
    pub(crate) fn batch(&self) -> Result<Batch, GitError> {
        let mut child = self.spawn(
            self.command()
                .args(["cat-file", "--batch"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        )?;
        let stdin = child.0.stdin.take().ok_or_else(broken_pipe)?;
        let stdout = child.0.stdout.take().ok_or_else(broken_pipe)?;
        let (requests, incoming) = mpsc::channel();
        let (outgoing, replies) = mpsc::channel();
        thread::Builder::new()
            .spawn(move || serve_batch(stdout, &incoming, &outgoing))
            .map_err(unavailable)?;
        Ok(Batch {
            stdin: Some(stdin),
            requests: Some(requests),
            replies,
            deadline: self.runtime.blob_deadline,
            _child: child,
        })
    }

    /// Checks that git is at least [`MINIMUM_VERSION`].
    pub(crate) fn check_version(&self) -> Result<(), GitError> {
        let printed = self.run("version", &["version"], Bound::Short)?;
        match (printed.code, parse_version(&printed.stdout)) {
            (Some(0), Some(version)) if version >= MINIMUM_VERSION => Ok(()),
            _ => Err(GitError::UnsupportedGit),
        }
    }
}

/// How much of a command's output is kept.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// Most bytes; more is [`GitError::OutputTooLarge`].
    bytes: u64,
    /// Most NUL-terminated records, when counted; more is [`GitError::TreeTooLarge`].
    records: Option<u64>,
}

/// Reads `pipe` to its end, stopping with an error as soon as a limit is passed, so
/// a flood is refused after little more than the limit instead of being buffered.
fn read_limited(mut pipe: impl Read, limits: Limits) -> io::Result<Result<Vec<u8>, GitError>> {
    let mut output = Vec::new();
    let mut records = 0_u64;
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        let read = match pipe.read(&mut chunk) {
            Ok(0) => return Ok(Ok(output)),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let bytes = chunk.get(..read).unwrap_or(&chunk);
        if let Some(most) = limits.records {
            records += bytes.iter().filter(|&&byte| byte == 0).count() as u64;
            if records > most {
                return Ok(Err(GitError::TreeTooLarge));
            }
        }
        if (output.len() + bytes.len()) as u64 > limits.bytes {
            return Ok(Err(GitError::OutputTooLarge));
        }
        output.extend_from_slice(bytes);
    }
}

/// One object asked of the batch process: the header git must answer with, and the
/// number of content bytes that follow it.
type BatchRequest = (Vec<u8>, u64);

/// A running `git cat-file --batch`, answering one request at a time. Dropping it
/// kills and reaps the process.
pub(crate) struct Batch {
    stdin: Option<ChildStdin>,
    requests: Option<Sender<BatchRequest>>,
    replies: Receiver<Option<Vec<u8>>>,
    deadline: Duration,
    // Declared last: the pipes above close before the process is killed and reaped.
    _child: Reaped,
}

impl Batch {
    /// Asks for object `name` and returns its content when git answers with exactly
    /// `header` followed by `size` bytes; `None` for any other answer, after which the
    /// batch answers nothing more. No answer by the deadline is [`GitError::Timeout`].
    pub(crate) fn fetch(
        &mut self,
        name: &str,
        header: String,
        size: u64,
    ) -> Result<Option<Vec<u8>>, GitError> {
        let (Some(stdin), Some(requests)) = (self.stdin.as_mut(), self.requests.as_ref()) else {
            return Ok(None);
        };
        if requests.send((header.into_bytes(), size)).is_err() {
            return Ok(None);
        }
        // A request is one short line, far below a pipe's buffer, so this cannot block
        // even when git is not reading.
        let written = stdin
            .write_all(format!("{name}\n").as_bytes())
            .and_then(|()| stdin.flush());
        if written.is_err() {
            self.close();
            return Ok(None);
        }
        match self.replies.recv_timeout(self.deadline) {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            Ok(None) => {
                self.close();
                Ok(None)
            }
            Err(_) => {
                self.close();
                Err(GitError::Timeout {
                    operation: "cat-file",
                })
            }
        }
    }

    /// Stops talking to the process. It is killed when the batch drops.
    fn close(&mut self) {
        self.stdin = None;
        self.requests = None;
    }
}

/// The helper thread of a [`Batch`]: reads one answer per request until an answer is
/// not the expected one or either side goes away.
fn serve_batch(
    stdout: ChildStdout,
    requests: &Receiver<BatchRequest>,
    replies: &Sender<Option<Vec<u8>>>,
) {
    let mut stdout = BufReader::new(stdout);
    for (header, size) in requests {
        let answer = read_answer(&mut stdout, &header, size);
        let ended = answer.is_none();
        if replies.send(answer).is_err() || ended {
            return;
        }
    }
}

/// Reads `header`, then exactly `size` bytes and the newline git ends an object with.
/// Nothing past the header is read unless the header is the expected one, so a tree
/// that lies about a size cannot make this read more than the caller asked for.
fn read_answer(stdout: &mut impl BufRead, header: &[u8], size: u64) -> Option<Vec<u8>> {
    let mut line = Vec::with_capacity(header.len());
    stdout
        .by_ref()
        .take(header.len() as u64)
        .read_until(b'\n', &mut line)
        .ok()?;
    if line != header {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    stdout.by_ref().take(size).read_to_end(&mut bytes).ok()?;
    let mut end = [0_u8; 1];
    stdout.read_exact(&mut end).ok()?;
    (bytes.len() as u64 == size && end == *b"\n").then_some(bytes)
}

/// Finds git in the absolute entries of `path` that lie outside `root`, and returns
/// its absolute path with the `PATH` those entries make. See [`Runtime`].
fn resolve(root: &Path, path: Option<&OsStr>) -> Result<(PathBuf, OsString), GitError> {
    let mut kept = Vec::new();
    let mut program = None;
    let mut inside_root = false;
    for directory in path.map(std::env::split_paths).into_iter().flatten() {
        if !directory.is_absolute() {
            continue;
        }
        // Canonical, so a link into the repository is seen for what it is.
        let Ok(directory) = fs::canonicalize(&directory) else {
            continue;
        };
        let candidate = directory.join(GIT_FILE_NAME);
        if directory.starts_with(root) {
            inside_root |= fs::metadata(&candidate).is_ok_and(|meta| meta.is_file());
            continue;
        }
        if program.is_none() {
            match classify_program(&candidate, root) {
                Program::Usable => program = Some(candidate),
                Program::InsideRoot => inside_root = true,
                Program::Unusable => {}
            }
        }
        if !kept.contains(&directory) {
            kept.push(directory);
        }
    }
    let program = program.ok_or(if inside_root {
        GitError::GitInsideRoot
    } else {
        GitError::GitUnavailable(io::ErrorKind::NotFound)
    })?;
    let path = std::env::join_paths(kept)
        .map_err(|_| GitError::GitUnavailable(io::ErrorKind::InvalidInput))?;
    Ok((program, path))
}

/// What a `git` found in a `PATH` directory is.
enum Program {
    /// An executable regular file outside the capture root, after following links.
    Usable,
    /// An executable regular file that resolves inside the capture root.
    InsideRoot,
    /// Missing, a directory, or not executable.
    Unusable,
}

fn classify_program(candidate: &Path, root: &Path) -> Program {
    let Ok(real) = fs::canonicalize(candidate) else {
        return Program::Unusable;
    };
    let Ok(meta) = fs::metadata(&real) else {
        return Program::Unusable;
    };
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = true;
    if !meta.is_file() || !executable {
        Program::Unusable
    } else if real.starts_with(root) {
        Program::InsideRoot
    } else {
        Program::Usable
    }
}

fn broken_pipe() -> GitError {
    GitError::GitUnavailable(io::ErrorKind::BrokenPipe)
}

fn unavailable(error: io::Error) -> GitError {
    GitError::GitUnavailable(error.kind())
}

/// The major and minor number of `git version 2.54.0 (Apple Git-157)`.
fn parse_version(output: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(output).ok()?;
    let mut numbers = text.strip_prefix("git version ")?.split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?;
    let digits = minor
        .find(|c: char| !c.is_ascii_digit())
        .map_or(minor, |end| &minor[..end]);
    Some((major, digits.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn limits(bytes: u64, records: Option<u64>) -> Limits {
        Limits { bytes, records }
    }

    fn git() -> Git {
        let root = fs::canonicalize(std::env::temp_dir()).unwrap();
        Git::new(root, &Runtime::from_environment())
            .expect("the git binary is required by these tests and was not found on PATH")
    }

    #[test]
    fn the_environment_is_exactly_the_fixed_one() {
        let git = git();
        let command = git.command();
        let names: BTreeSet<_> = command.get_envs().map(|(name, _)| name).collect();
        let mut expected: BTreeSet<_> = ENVIRONMENT
            .iter()
            .map(|(name, _)| OsStr::new(name))
            .collect();
        expected.insert(OsStr::new("PATH"));
        assert_eq!(names, expected);
        assert!(command.get_envs().all(|(_, value)| value.is_some()));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, GLOBAL_ARGUMENTS.map(OsStr::new));
        assert!(Path::new(command.get_program()).is_absolute());
    }

    /// The arguments and environment of every git process, written out. Each line is
    /// a defence; changing one must be a decision, so this list is literal and does
    /// not reuse the constants it checks. Several lines are defence in depth with
    /// another (`--no-optional-locks` and `GIT_OPTIONAL_LOCKS`, `protocol.allow=never`
    /// and `GIT_NO_LAZY_FETCH`, `--no-replace-objects` and `GIT_NO_REPLACE_OBJECTS`,
    /// the two system-configuration switches); for those this test is the only pin.
    #[cfg(unix)]
    #[test]
    fn the_command_line_and_environment_are_pinned() {
        let git = git();
        let command = git.command();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "--no-pager",
                "--no-replace-objects",
                "--no-optional-locks",
                "--literal-pathspecs",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.allow=never",
            ]
        );
        let mut envs: Vec<_> = command
            .get_envs()
            .filter(|(name, _)| *name != "PATH")
            .map(|(name, value)| (name.to_str().unwrap(), value.and_then(OsStr::to_str)))
            .collect();
        envs.sort();
        assert_eq!(
            envs,
            [
                ("GIT_CONFIG_GLOBAL", Some("/dev/null")),
                ("GIT_CONFIG_NOSYSTEM", Some("1")),
                ("GIT_CONFIG_SYSTEM", Some("/dev/null")),
                ("GIT_NO_LAZY_FETCH", Some("1")),
                ("GIT_NO_REPLACE_OBJECTS", Some("1")),
                ("GIT_OPTIONAL_LOCKS", Some("0")),
                ("GIT_TERMINAL_PROMPT", Some("0")),
                ("LC_ALL", Some("C")),
            ]
        );
        assert_eq!(command.get_current_dir(), Some(git.root()));
    }

    /// Run through the real binary: variables of the calling process do not reach git.
    #[test]
    fn nothing_is_inherited_from_the_calling_process() {
        let listed = git().run("var", &["var", "-l"], Bound::Short).unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout);
        // No user or system configuration is visible, only the command-line overrides.
        assert!(listed.contains("core.fsmonitor=false"), "{listed}");
        assert!(!listed.contains("user.name="), "{listed}");
        assert!(!listed.contains("user.email="), "{listed}");
    }

    #[test]
    fn only_absolute_entries_outside_the_root_are_searched() {
        let root = fs::canonicalize(std::env::temp_dir()).unwrap();
        let not_found = Err(GitError::GitUnavailable(io::ErrorKind::NotFound));
        let real = git();
        let real_dir = real.program.parent().unwrap().to_owned();
        let join = |parts: &[&OsStr]| std::env::join_paths(parts).unwrap();

        assert_eq!(resolve(&root, None), not_found);
        for path in ["", ".", "bin", "./node_modules/.bin", ":", "::."] {
            assert_eq!(
                resolve(&root, Some(OsStr::new(path))),
                not_found,
                "{path:?}"
            );
        }
        // Relative and empty entries are dropped from the PATH git gets, too.
        let mixed = join(&[
            OsStr::new(""),
            OsStr::new("."),
            OsStr::new("./node_modules/.bin"),
            real_dir.as_os_str(),
            OsStr::new("/nonexistent-veryn-git-dir"),
            real_dir.as_os_str(),
        ]);
        let (program, path) = resolve(&root, Some(&mixed)).unwrap();
        assert_eq!(program, real.program);
        assert_eq!(path, real_dir.as_os_str());
        // An absolute entry inside the root is the repository's, not the user's, and
        // git found only there is said to be so.
        assert_eq!(
            resolve(&real_dir, Some(real_dir.as_os_str())),
            Err(GitError::GitInsideRoot)
        );
    }

    #[test]
    fn output_past_the_bound_is_an_error() {
        let git = git();
        assert!(git.run("version", &["version"], Bound::Short).is_ok());
        assert_eq!(
            git.run_within("version", &["version"], limits(3, None), COMMAND_DEADLINE)
                .err(),
            Some(GitError::OutputTooLarge)
        );
        // A deadline too far away to represent does not panic.
        assert!(
            git.run_within("version", &["version"], limits(64, None), Duration::MAX)
                .is_ok()
        );
    }

    /// Records are counted as they arrive: the reader stops at the first chunk that
    /// passes a limit and never buffers the flood behind it.
    #[test]
    fn a_flood_is_refused_as_soon_as_a_limit_is_passed() {
        struct Flood(u64);
        impl Read for Flood {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                self.0 += buffer.len() as u64;
                buffer.fill(0);
                Ok(buffer.len())
            }
        }
        let mut flood = Flood(0);
        assert_eq!(
            read_limited(&mut flood, limits(u64::MAX, Some(1000))).unwrap(),
            Err(GitError::TreeTooLarge)
        );
        assert_eq!(flood.0, 64 * 1024);
        let mut flood = Flood(0);
        assert_eq!(
            read_limited(&mut flood, limits(1024 * 1024, None)).unwrap(),
            Err(GitError::OutputTooLarge)
        );
        assert!(flood.0 <= 2 * 1024 * 1024);
        // At the limits exactly, everything is kept.
        let exact = read_limited(&b"a\0b\0"[..], limits(4, Some(2))).unwrap();
        assert_eq!(exact, Ok(b"a\0b\0".to_vec()));
        assert_eq!(
            read_limited(&b"a\0b\0"[..], limits(4, Some(1))).unwrap(),
            Err(GitError::TreeTooLarge)
        );
        assert_eq!(
            read_limited(&b"a\0b\0"[..], limits(3, Some(2))).unwrap(),
            Err(GitError::OutputTooLarge)
        );
    }

    #[test]
    fn a_batch_answer_must_be_exactly_the_expected_one() {
        let mut stdout = BufReader::new(&b"abc blob 3\nxyz\n"[..]);
        assert_eq!(
            read_answer(&mut stdout, b"abc blob 3\n", 3).unwrap(),
            b"xyz"
        );
        for (answer, header, size) in [
            (&b"abc missing\n"[..], &b"abc blob 3\n"[..], 3),
            (b"abc blob 9\nxyzxyzxyz\n", b"abc blob 3\n", 3),
            (b"abc tree 3\nxyz\n", b"abc blob 3\n", 3),
            (b"abc blob 3\nxy", b"abc blob 3\n", 3),
            (b"abc blob 3\nxyzw", b"abc blob 3\n", 3),
            (b"", b"abc blob 3\n", 3),
        ] {
            let mut stdout = BufReader::new(answer);
            assert_eq!(read_answer(&mut stdout, header, size), None);
        }
    }

    /// A program that never answers, in place of git: both kinds of call give up at
    /// their deadline and leave no process behind.
    #[cfg(unix)]
    #[test]
    fn a_silent_process_is_killed_at_the_deadline() {
        use std::os::unix::fs::PermissionsExt;

        /// A fresh directory, removed when dropped even if the test fails.
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let name = format!("veryn-git-unit-silent-{}-{started}", std::process::id());
        let scratch = Scratch(git().root.join(name));
        fs::create_dir(&scratch.0).unwrap();
        let program = scratch.0.join("silent");
        fs::write(
            &program,
            "#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\nexec sleep 600\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        // A script just written can be "text file busy" on Linux while another thread
        // is between fork and exec; wait until it starts.
        while let Err(error) = Command::new(&program).arg("--probe").status() {
            assert_eq!(error.kind(), io::ErrorKind::ExecutableFileBusy, "{error}");
            thread::sleep(Duration::from_millis(10));
        }
        let spawned = Arc::new(Mutex::new(Vec::new()));
        let mut silent = git();
        silent.program = program;
        silent.runtime.blob_deadline = Duration::from_millis(300);
        silent.runtime.spawned = Some(Arc::clone(&spawned));

        let started = Instant::now();
        assert_eq!(
            silent
                .run_within(
                    "silent",
                    &[],
                    limits(SHORT_OUTPUT, None),
                    Duration::from_millis(300)
                )
                .err(),
            Some(GitError::Timeout {
                operation: "silent"
            })
        );
        let mut batch = silent.batch().unwrap();
        assert_eq!(
            batch.fetch("abc", "abc blob 1\n".to_owned(), 1),
            Err(GitError::Timeout {
                operation: "cat-file"
            })
        );
        // After a timeout the batch answers nothing more, without waiting again.
        assert_eq!(batch.fetch("abc", "abc blob 1\n".to_owned(), 1), Ok(None));
        drop(batch);
        assert!(started.elapsed() < Duration::from_secs(60));

        let spawned = spawned.lock().unwrap();
        assert_eq!(spawned.len(), 2);
        for pid in spawned.iter() {
            let listed = Command::new("ps")
                .args(["-p", &pid.to_string()])
                .output()
                .unwrap();
            assert!(!listed.status.success(), "process {pid} was left behind");
        }
    }

    #[test]
    fn versions_parse_and_old_ones_are_refused() {
        for (text, version) in [
            ("git version 2.54.0 (Apple Git-157)\n", Some((2, 54))),
            ("git version 2.45.1\n", Some((2, 45))),
            ("git version 2.45.0.windows.1\n", Some((2, 45))),
            ("git version 2.45.0-rc0\n", Some((2, 45))),
            ("git version 2.45-rc0\n", Some((2, 45))),
            ("git version 2.9.rc1\n", Some((2, 9))),
            ("git version 3.0\n", Some((3, 0))),
            ("git version 2\n", None),
            ("git 2.54.0\n", None),
            ("", None),
        ] {
            assert_eq!(parse_version(text.as_bytes()), version, "{text}");
        }
        assert!((2, 9) < MINIMUM_VERSION && (3, 0) > MINIMUM_VERSION);
        git().check_version().unwrap();
    }
}
