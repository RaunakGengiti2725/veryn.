//! Regression tests for defects found in review of the record store: what opening a
//! store may delete, what happens when the lock file is removed under a live store,
//! the modes of what the store creates, each write error, and the lock across two
//! processes.
//!
//! Each test works in its own new directory under the system temp directory and
//! removes it when done.
#![cfg(unix)]

use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use veryn_core::id::ContentDigest;
use veryn_store::record::{AnalyzerVersion, Lookup, Store, StoreError};

/// A new, empty directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let mut n = 0_u32;
        loop {
            let name = format!("veryn-record-{label}-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("cannot create {}: {e}", dir.display()),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(b"veryn test 1").unwrap()
}

fn open(root: &Path) -> Store {
    Store::open(root, version()).unwrap()
}

fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// Opening used to enter every directory under the root and delete every entry whose
/// name started with `.tmp-`.
#[test]
fn opening_a_store_deletes_only_its_own_stale_temp_files() {
    let dir = TempDir::new("sweep-scope");
    let outside = TempDir::new("sweep-scope-outside");
    let outside_file = outside.path().join("precious");
    fs::write(&outside_file, b"outside the store").unwrap();

    // A directory that is not the store's, holding a file with a temp-looking name.
    fs::create_dir(dir.path().join("other")).unwrap();
    let in_other_dir = dir.path().join("other").join(".tmp-x");
    fs::write(&in_other_dir, b"user data").unwrap();

    let store = open(dir.path());
    store.put(&key("k"), b"value").unwrap();
    let shard = store.record_path(&key("k")).parent().unwrap().to_path_buf();
    drop(store);

    // Temp-looking names in a real shard: a file and a symlink.
    let in_shard = shard.join(".tmp-notes");
    fs::write(&in_shard, b"user data").unwrap();
    let link_in_shard = shard.join(".tmp-1-1");
    symlink(&outside_file, &link_in_shard).unwrap();

    // In the store's temp directory: things that are not the store's temp files.
    let temp_dir = dir.path().join("tmp");
    fs::create_dir_all(&temp_dir).unwrap();
    let wrong_name = temp_dir.join("notes.txt");
    fs::write(&wrong_name, b"user data").unwrap();
    let half_name = temp_dir.join("12-x");
    fs::write(&half_name, b"user data").unwrap();
    let link = temp_dir.join("7-7");
    symlink(&outside_file, &link).unwrap();
    let subdir = temp_dir.join("8-8");
    fs::create_dir(&subdir).unwrap();
    // And one genuine leftover from a crashed writer.
    let stale = temp_dir.join("1-1");
    fs::write(&stale, b"half a rec").unwrap();

    let store = open(dir.path());

    for survivor in [&in_other_dir, &in_shard, &wrong_name, &half_name] {
        assert_eq!(
            fs::read(survivor).unwrap(),
            b"user data",
            "{}",
            survivor.display()
        );
    }
    for survivor in [&link_in_shard, &link] {
        assert!(
            fs::symlink_metadata(survivor).unwrap().is_symlink(),
            "{}",
            survivor.display()
        );
    }
    assert!(subdir.is_dir());
    assert_eq!(fs::read(&outside_file).unwrap(), b"outside the store");
    assert!(!stale.exists(), "the stale temp file was not removed");
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value".to_vec()));
}

#[test]
fn a_symlink_where_the_temp_directory_should_be_is_an_error() {
    let dir = TempDir::new("templink");
    let outside = TempDir::new("templink-outside");
    let bait = outside.path().join("1-1");
    fs::write(&bait, b"not ours").unwrap();
    symlink(outside.path(), dir.path().join("tmp")).unwrap();
    assert_eq!(
        Store::open(dir.path(), version()).err(),
        Some(StoreError::TempDirNotDirectory)
    );
    assert_eq!(fs::read(&bait).unwrap(), b"not ours");
}

/// With the lock file deleted, a second opener believes it is alone and cleans up. A
/// temp file that a writer still has open and locked must survive that.
#[test]
fn a_temp_file_in_use_survives_cleanup_after_the_lock_file_is_deleted() {
    let dir = TempDir::new("lockgone");
    let first = open(dir.path());
    let in_flight = dir.path().join("tmp").join("424242-0");
    let writer = fs::File::create(&in_flight).unwrap();
    writer.lock().unwrap();

    fs::remove_file(dir.path().join("LOCK")).unwrap();
    let second = open(dir.path());
    assert!(in_flight.exists(), "cleanup removed a temp file in use");

    // Once the writer is gone (here: its handle is closed), the file is debris.
    drop(writer);
    drop(second);
    drop(first);
    drop(open(dir.path()));
    assert!(!in_flight.exists());
}

/// A writer keeps writing while another thread repeatedly deletes the lock file and
/// reopens the store. Before the fix almost every write failed with `Rename(NotFound)`,
/// because each reopen deleted the writer's temp file.
#[test]
fn a_live_writer_loses_no_write_when_the_lock_file_is_deleted_and_the_store_reopened() {
    let dir = TempDir::new("lockchurn");
    let store = open(dir.path());
    let stop = AtomicBool::new(false);
    let payload = vec![7_u8; 256 * 1024];

    let (puts, errors, opens) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut errors = Vec::new();
            let mut puts = 0_u64;
            while !stop.load(Ordering::Relaxed) {
                let name = format!("k{}", puts % 4);
                if let Err(error) = store.put(&key(&name), &payload) {
                    errors.push(error);
                }
                puts += 1;
            }
            (puts, errors)
        });
        let end = Instant::now() + Duration::from_millis(1500);
        let mut opens = 0_u64;
        while Instant::now() < end {
            let _ = fs::remove_file(dir.path().join("LOCK"));
            drop(open(dir.path()));
            opens += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let (puts, errors) = writer.join().unwrap();
        (puts, errors, opens)
    });

    assert!(puts > 0 && opens > 0);
    assert!(
        errors.is_empty(),
        "{} of {puts} puts failed across {opens} reopens; first: {:?}",
        errors.len(),
        errors.first()
    );
    for n in 0..puts.min(4) {
        assert_eq!(
            store.get(&key(&format!("k{n}"))),
            Lookup::Hit(payload.clone())
        );
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

/// The store asks for 0700 directories and 0600 files. A umask can only clear bits, so
/// whatever umask this test runs under, no group or other bit may be set. What this
/// does not show is behavior under a umask that clears owner bits.
#[test]
fn what_the_store_creates_is_private_to_its_owner() {
    let dir = TempDir::new("modes");
    let root = dir.path().join("parent").join("store");
    let store = open(&root);
    store.put(&key("k"), b"value").unwrap();
    let record = store.record_path(&key("k"));

    let directories = [
        dir.path().join("parent"),
        root.clone(),
        root.join("tmp"),
        record.parent().unwrap().to_path_buf(),
    ];
    for directory in &directories {
        assert_eq!(mode(directory) & !0o700, 0, "{}", directory.display());
    }
    for file in [&root.join("LOCK"), &record] {
        assert_eq!(mode(file) & !0o600, 0, "{}", file.display());
    }
}

#[test]
fn an_existing_root_keeps_its_mode() {
    let dir = TempDir::new("modes-existing");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    drop(open(dir.path()));
    assert_eq!(mode(dir.path()), 0o755);
}

/// Sets a directory's mode for the life of the guard, then restores it so the test
/// directory can be removed.
struct ModeGuard(PathBuf, u32);

impl ModeGuard {
    fn set(path: &Path, new_mode: u32) -> Self {
        let old = mode(path);
        fs::set_permissions(path, fs::Permissions::from_mode(new_mode)).unwrap();
        Self(path.to_path_buf(), old)
    }
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

/// Whether this process can still create files in a read-only directory, as root can.
/// The permission tests below prove nothing in that case and return early.
fn ignores_permissions(read_only_dir: &Path) -> bool {
    let probe = read_only_dir.join("probe");
    let created = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    created
}

#[test]
fn a_read_only_root_without_a_lock_file_is_a_lock_error() {
    let dir = TempDir::new("ro-root-open");
    let _guard = ModeGuard::set(dir.path(), 0o500);
    if ignores_permissions(dir.path()) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    assert_eq!(
        Store::open(dir.path(), version()).err(),
        Some(StoreError::Lock(io::ErrorKind::PermissionDenied))
    );
}

#[test]
fn a_read_only_root_cannot_take_a_new_shard() {
    let dir = TempDir::new("ro-root-put");
    let store = open(dir.path());
    let _guard = ModeGuard::set(dir.path(), 0o500);
    if ignores_permissions(dir.path()) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    assert_eq!(
        store.put(&key("k"), b"value"),
        Err(StoreError::CreateShard(io::ErrorKind::PermissionDenied))
    );
    assert_eq!(store.get(&key("k")), Lookup::Miss);
}

#[test]
fn a_read_only_temp_directory_cannot_take_a_temp_file() {
    let dir = TempDir::new("ro-tmp");
    let store = open(dir.path());
    store.put(&key("k"), b"old").unwrap();
    let _guard = ModeGuard::set(&dir.path().join("tmp"), 0o500);
    if ignores_permissions(&dir.path().join("tmp")) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    assert_eq!(
        store.put(&key("k"), b"new"),
        Err(StoreError::CreateTemp(io::ErrorKind::PermissionDenied))
    );
    // The failed write left the old record in place.
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"old".to_vec()));
}

/// The cache write failing must not cost the caller the result it computed.
#[test]
fn a_failed_cache_write_still_returns_the_computed_payload() {
    let dir = TempDir::new("rebuild-unwritable");
    let store = open(dir.path());
    store.put(&key("k"), b"old").unwrap();
    fs::write(store.record_path(&key("k")), b"corrupt").unwrap();
    let _guard = ModeGuard::set(&dir.path().join("tmp"), 0o500);
    if ignores_permissions(&dir.path().join("tmp")) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    let (payload, stored) = store.get_or_rebuild(&key("k"), || b"computed".to_vec());
    assert_eq!(payload, b"computed");
    assert_eq!(
        stored,
        Err(StoreError::CreateTemp(io::ErrorKind::PermissionDenied))
    );
}

/// Environment variable that turns [`child_process_holds_the_store_open`] from a no-op
/// into the body of a child process. Its value is the store root.
const CHILD_ROOT: &str = "VERYN_RECORD_TEST_CHILD_ROOT";

/// What the child prints once it holds the store open.
const CHILD_READY: &str = "STORE-HELD";

/// Not a test of its own. The two-process test below runs this test binary again with
/// [`CHILD_ROOT`] set, selecting only this function; in a normal run it returns at once.
#[test]
fn child_process_holds_the_store_open() {
    let Some(root) = std::env::var_os(CHILD_ROOT) else {
        return;
    };
    let _store = open(Path::new(&root));
    let mut stdout = io::stdout();
    writeln!(stdout, "{CHILD_READY}").unwrap();
    stdout.flush().unwrap();
    // The parent kills this process. The sleep is bounded so that a parent that dies
    // first does not leave a child behind for long.
    std::thread::sleep(Duration::from_secs(30));
}

/// Kills and reaps the child on drop, so a failing assertion cannot orphan it.
struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The store lock works between processes: while another process has the store open,
/// an opener does not clean up; once that process is killed, the kernel releases its
/// lock and the next opener does.
#[test]
fn another_process_holding_the_store_open_suppresses_cleanup_until_it_dies() {
    let dir = TempDir::new("two-process");
    drop(open(dir.path()));

    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "child_process_holds_the_store_open",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ROOT, dir.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut child = ChildGuard(child);
    let output = io::BufReader::new(child.0.stdout.take().unwrap());
    let ready = output
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(CHILD_READY));
    assert!(ready, "the child exited without opening the store");

    // Planted now, because the child, opening alone, would have removed it.
    let stale = dir.path().join("tmp").join("1-1");
    fs::write(&stale, b"half a rec").unwrap();

    // The child is alive and holds the lock shared: no cleanup.
    let store = open(dir.path());
    assert!(
        stale.exists(),
        "cleanup ran while another process had the store open"
    );
    store
        .put(&key("k"), b"written beside the other process")
        .unwrap();
    drop(store);

    // SIGKILL: the child runs no cleanup code, so only the kernel can release its lock.
    drop(child);
    drop(open(dir.path()));
    assert!(
        !stale.exists(),
        "cleanup did not run after the other process died"
    );
}

/// Root shapes. A root that is a symlink to a directory is followed: the path is
/// resolved once, when the store is opened.
#[test]
fn a_root_that_is_a_symlink_to_a_directory_is_followed() {
    let dir = TempDir::new("root-symlink");
    let real = dir.path().join("real");
    fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    symlink(&real, &link).unwrap();

    let store = open(&link);
    store.put(&key("k"), b"value").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value".to_vec()));
    assert!(
        store
            .record_path(&key("k"))
            .starts_with(real.canonicalize().unwrap())
    );
    drop(store);
    assert_eq!(open(&real).get(&key("k")), Lookup::Hit(b"value".to_vec()));
}

/// A root that is a symlink to nothing is refused: the store does not create a
/// directory at the far end of a link.
#[test]
fn a_root_that_is_a_dangling_symlink_is_a_root_error() {
    let dir = TempDir::new("root-dangling");
    let target = dir.path().join("missing");
    let link = dir.path().join("link");
    symlink(&target, &link).unwrap();
    assert_eq!(
        Store::open(&link, version()).err(),
        Some(StoreError::Root(io::ErrorKind::AlreadyExists))
    );
    assert!(!target.exists());
}

/// A root that became read-only after the store was set up still opens and serves
/// reads; a write that needs a new shard directory fails with a typed error.
#[test]
fn a_read_only_root_that_was_set_up_before_opens_and_serves_reads() {
    let dir = TempDir::new("root-readonly");
    open(dir.path()).put(&key("k"), b"value").unwrap();
    let _guard = ModeGuard::set(dir.path(), 0o500);
    if ignores_permissions(dir.path()) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    let store = open(dir.path());
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value".to_vec()));
    // An existing shard and the temp directory are still writable.
    store.put(&key("k"), b"replaced").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"replaced".to_vec()));
    // A key in a shard that does not exist yet cannot be written.
    let new_shard_key = (0..=255_u8)
        .map(|n| key(&format!("probe {n}")))
        .find(|candidate| !store.record_path(candidate).parent().unwrap().exists())
        .unwrap();
    assert_eq!(
        store.put(&new_shard_key, b"x"),
        Err(StoreError::CreateShard(io::ErrorKind::PermissionDenied))
    );
}
