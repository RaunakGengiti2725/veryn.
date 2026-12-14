//! Regression tests for defects found in review of the record store: what opening a
//! store may delete, a lock file removed under a live store, the modes of what the
//! store creates, each write error, the retry paths of a write, and the locks across
//! two processes.

use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use veryn_store::record::{Lookup, StoreError};

use crate::support::{ModeGuard, TempDir, key, open, try_open, version};

/// Cleanup removes only what the store itself would have written: a regular file,
/// directly in `tmp/`, with a name the store generates.
#[test]
fn opening_a_store_deletes_only_its_own_stale_temp_files() {
    let dir = TempDir::new("sweep-scope");
    let outside = TempDir::new("sweep-scope-outside");
    let outside_file = outside.path().join("precious");
    fs::write(&outside_file, b"outside the store").unwrap();
    drop(open(dir.path()));

    let temp_dir = dir.path().join("tmp");
    let wrong_name = temp_dir.join("notes.txt");
    fs::write(&wrong_name, b"user data").unwrap();
    let half_name = temp_dir.join("12-x");
    fs::write(&half_name, b"user data").unwrap();
    let link = temp_dir.join("7-7");
    symlink(&outside_file, &link).unwrap();
    let subdir = temp_dir.join("8-8");
    fs::create_dir(&subdir).unwrap();
    let stale = temp_dir.join("1-1");
    fs::write(&stale, b"half a rec").unwrap();

    drop(open(dir.path()));

    for survivor in [&wrong_name, &half_name] {
        assert_eq!(fs::read(survivor).unwrap(), b"user data");
    }
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(subdir.is_dir());
    assert_eq!(fs::read(&outside_file).unwrap(), b"outside the store");
    assert!(!stale.exists(), "the stale temp file was not removed");
}

#[test]
fn a_symlink_where_the_temp_directory_should_be_is_an_error() {
    let dir = TempDir::new("templink");
    let outside = TempDir::new("templink-outside");
    let bait = outside.path().join("1-1");
    fs::write(&bait, b"not ours").unwrap();
    symlink(outside.path(), dir.path().join("tmp")).unwrap();
    assert_eq!(
        try_open(dir.path(), version()).err(),
        Some(StoreError::TempDirNotDirectory)
    );
    assert_eq!(fs::read(&bait).unwrap(), b"not ours");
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
        // Stops the writer even if an open below panics, so the test fails, not hangs.
        let _stop = StopOnDrop(&stop);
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
        try_open(dir.path(), version()).err(),
        Some(StoreError::Lock(io::ErrorKind::PermissionDenied))
    );
}

/// With the temp directory read-only a write fails with a typed error and leaves the
/// old record alone, and the rebuild helper still hands back what it computed: a
/// failed cache write must not cost the caller its result.
#[test]
fn a_read_only_temp_directory_fails_the_write_but_not_the_caller() {
    let dir = TempDir::new("ro-tmp");
    let store = open(dir.path());
    store.put(&key("k"), b"old").unwrap();
    let _guard = ModeGuard::set(&dir.path().join("tmp"), 0o500);
    if ignores_permissions(&dir.path().join("tmp")) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    let denied = Err(StoreError::CreateTemp(io::ErrorKind::PermissionDenied));
    assert_eq!(store.put(&key("k"), b"new"), denied);
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"old".to_vec()));

    fs::write(store.record_path(&key("k")), b"corrupt").unwrap();
    let (payload, stored) = store.get_or_rebuild(&key("k"), || b"computed".to_vec());
    assert_eq!((payload, stored), (b"computed".to_vec(), denied));
}

/// Environment variable that turns [`child_process_holds_the_store_open`] from a no-op
/// into the body of a child process. Its value is the store root.
const CHILD_ROOT: &str = "VERYN_RECORD_TEST_CHILD_ROOT";

/// What the child prints once it holds the store open.
const CHILD_READY: &str = "STORE-HELD";

/// The temp file the child keeps locked, as a writer in the middle of a write would.
const CHILD_TEMP: &str = "424242-0";

/// Not a test of its own. The two-process test below runs this test binary again with
/// [`CHILD_ROOT`] set, selecting only this function; in a normal run it returns at once.
#[test]
fn child_process_holds_the_store_open() {
    let Some(root) = std::env::var_os(CHILD_ROOT) else {
        return;
    };
    let root = Path::new(&root);
    let _store = open(root);
    let temp = fs::File::create(root.join("tmp").join(CHILD_TEMP)).unwrap();
    temp.lock().unwrap();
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

/// Both kinds of lock work between processes. While another process has the store
/// open and a temp file locked, the store lock cannot be taken exclusive and cleanup
/// keeps that temp file. Once the process is killed, the kernel releases both.
#[test]
fn locks_held_by_another_process_are_honored_until_it_dies() {
    let dir = TempDir::new("two-process");
    drop(open(dir.path()));

    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "regression::child_process_holds_the_store_open",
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

    let in_use = dir.path().join("tmp").join(CHILD_TEMP);
    let stale = dir.path().join("tmp").join("1-1");
    fs::write(&stale, b"half a rec").unwrap();
    let lock = fs::File::open(dir.path().join("LOCK")).unwrap();

    // The child is alive: the store lock is held shared, its temp file is kept, and
    // debris beside it is still collected.
    assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
    let store = open(dir.path());
    assert!(
        in_use.exists(),
        "cleanup removed another process's temp file in use"
    );
    assert!(
        !stale.exists(),
        "cleanup skipped debris while another process was open"
    );
    store
        .put(&key("k"), b"written beside the other process")
        .unwrap();
    drop(store);

    // SIGKILL: the child runs no cleanup code, so only the kernel can release its locks.
    drop(child);
    lock.try_lock().unwrap();
    lock.unlock().unwrap();
    drop(open(dir.path()));
    assert!(
        !in_use.exists(),
        "the dead process's temp file was not collected"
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
        try_open(&link, version()).err(),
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

/// Sets the flag when dropped, so a panicking test body still stops its helper thread
/// and the test fails instead of hanging.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Runs `body` while another thread runs `interfere` in a tight loop.
fn while_interfering<T>(interfere: impl Fn() + Sync, body: impl FnOnce() -> T) -> T {
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                interfere();
            }
        });
        let _stop = StopOnDrop(&stop);
        body()
    })
}

/// Something that ignores the temp-file locks deletes every temp file as fast as it
/// can. A write must then either succeed for real or say that it failed: an `Ok` whose
/// record is not there would be a lost write reported as stored.
#[test]
fn a_write_whose_temp_files_are_deleted_succeeds_for_real_or_reports_it() {
    let dir = TempDir::new("temp-deleter");
    let store = open(dir.path());
    let temp_dir = dir.path().join("tmp");
    let delete_all = || {
        for entry in fs::read_dir(&temp_dir).into_iter().flatten().flatten() {
            let _ = fs::remove_file(entry.path());
        }
    };

    let (stored, removed) = while_interfering(delete_all, || {
        let (mut stored, mut removed) = (0_u32, 0_u32);
        for n in 0..150_u32 {
            let name = format!("k{}", n % 3);
            let mut payload = vec![n as u8; 128 * 1024];
            payload.extend_from_slice(&n.to_le_bytes());
            match store.put(&key(&name), &payload) {
                Ok(()) => {
                    assert_eq!(store.get(&key(&name)), Lookup::Hit(payload), "put {n}");
                    stored += 1;
                }
                Err(StoreError::TempRemoved) => removed += 1,
                Err(other) => panic!("put {n} failed with {other:?}"),
            }
        }
        (stored, removed)
    });
    assert_eq!(stored + removed, 150);
    // No count is asserted for either outcome: how often the deleter wins depends on
    // how long a flush takes on this machine.
}

/// The record's shard directory is deleted while writes to it are in flight. The temp
/// file is intact, so the failure names the shard or the rename, never `TempRemoved`.
#[test]
fn a_write_whose_shard_is_deleted_reports_the_rename_not_a_removed_temp_file() {
    let dir = TempDir::new("shard-deleter");
    let store = open(dir.path());
    let root = dir.path().to_path_buf();
    // Removes every empty shard directory; one holding a record cannot be removed.
    let delete_empty_shards = || {
        for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
            if entry.file_name().len() == 2 {
                let _ = fs::remove_dir(entry.path());
            }
        }
    };

    while_interfering(delete_empty_shards, || {
        for n in 0..300_u32 {
            let name = format!("fresh shard {n}");
            match store.put(&key(&name), b"value") {
                Ok(()) => assert_eq!(store.get(&key(&name)), Lookup::Hit(b"value".to_vec())),
                // macOS reports a rename into a directory that is being removed as
                // invalid input, not as not found.
                Err(StoreError::Rename(io::ErrorKind::NotFound | io::ErrorKind::InvalidInput)) => {}
                // The shard went between its creation and the check that it is a
                // directory.
                Err(StoreError::CreateShard(io::ErrorKind::NotFound)) => {}
                Err(other) => panic!("put {n} failed with {other:?}"),
            }
        }
    });
}

#[test]
fn a_temp_directory_deleted_under_an_open_store_is_put_back_by_the_next_write() {
    let dir = TempDir::new("tmp-gone");
    let store = open(dir.path());
    store.put(&key("before"), b"1").unwrap();
    fs::remove_dir_all(dir.path().join("tmp")).unwrap();

    store.put(&key("after"), b"2").unwrap();
    assert_eq!(store.get(&key("after")), Lookup::Hit(b"2".to_vec()));
    assert!(dir.path().join("tmp").is_dir());
    assert_eq!(fs::read_dir(dir.path().join("tmp")).unwrap().count(), 0);
}

#[test]
fn a_read_only_root_without_a_temp_directory_is_a_temp_directory_error() {
    let dir = TempDir::new("ro-root-no-tmp");
    drop(open(dir.path()));
    fs::remove_dir(dir.path().join("tmp")).unwrap();
    let _guard = ModeGuard::set(dir.path(), 0o500);
    if ignores_permissions(dir.path()) {
        eprintln!("SKIPPED a permission test: this user ignores file modes");
        return;
    }
    assert_eq!(
        try_open(dir.path(), version()).err(),
        Some(StoreError::CreateTempDir(io::ErrorKind::PermissionDenied))
    );
}
