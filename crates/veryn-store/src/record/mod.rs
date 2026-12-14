//! Immutable records on plain files, looked up by key and verified on every read
//! (IMPLEMENTATION_PLAN.md Phase B).
//!
//! # What a record is
//!
//! A record is an opaque payload behind a versioned envelope
//! `{magic, schema, analyzer_version, key, payload_len, payload_b3}`; [`encode`] pins the
//! layout. This module never interprets or serializes the payload: bytes in, the same
//! bytes out. Whatever encoding the query layer later chooses, it cannot invalidate this
//! one.
//!
//! # What the address is
//!
//! The address is a **caller-supplied 32-byte key digest**, not the digest of the
//! payload. A cache is asked "what is the result for these inputs?" before the result
//! exists, so the lookup key has to be computable from the inputs alone: the caller
//! hashes its complete cache key (source digest, versions, configuration, dependency
//! fingerprints) into a [`ContentDigest`](veryn_core::id::ContentDigest) and that is
//! the address. A store addressed purely by payload digest could only answer "do you
//! have these bytes?", which a cache never asks.
//!
//! The payload digest is still in every record, as `payload_b3`, and is recomputed on
//! every read. So the key says *where* a record is and the digest proves *what* it is.
//! The key is also stored inside the envelope, so a record file copied or moved to
//! another key's path is rejected.
//!
//! Records are immutable in the content-addressed sense: a key is a digest of every
//! input of a pure computation, so it determines its payload, and the bytes of a record
//! depend only on `(key, analyzer_version, payload)`.
//!
//! # Never trusting a record
//!
//! [`decode`] accepts a file only if it is byte for byte what [`encode`] would write for
//! the expected key and the running [`AnalyzerVersion`]. Anything else, including a
//! record written by another schema or analyzer version, is an [`InvalidReason`]: the
//! caller recomputes and overwrites. A version skew is therefore a rebuild, not an
//! error, and no record is ever migrated or reinterpreted.
//!
//! [`Store::get`] adds the file-level checks. The record path and its shard directory
//! must be a real file in a real directory: a symlink, a directory, or a special file is
//! [`Lookup::Invalid`] and is not opened. That check narrows what the store will open;
//! it is not the guarantee (see "Who is trusted"). The guarantee is that bytes are
//! returned only if they verify as a record for the requested key and the running
//! analyzer version, wherever they came from. The
//! file's size is checked against the store's limit before a byte is read, and the read
//! itself is bounded, so a hostile file cannot make the store allocate more than the
//! limit. Bytes are read once into memory through `File`; nothing is memory-mapped.
//!
//! Two stores open on one root with different analyzer versions share record paths.
//! Each sees the other's records as a version skew and overwrites them, so the last
//! writer wins and the other rebuilds on its next lookup. That is correct but wasteful;
//! callers that run two versions side by side should give each its own root.
//!
//! # Who is trusted
//!
//! The store defends against bad *contents*: any bytes in a record file are either
//! verified or rejected. It does not defend against a hostile party who can *write to
//! the store directory*. The path checks above (no symlinks, no special files) are made
//! before the file is opened, and `std` offers no way to make the check and the open
//! one step, so someone who can rename files in the store at the right moment can still
//! make a reader open a FIFO and block, or make an opener create its lock file through
//! a symlink. Such a party can also do simpler damage: plant a correctly formed record
//! with a wrong payload, delete records, or make writes fail. All of that is out of
//! scope. The store directory must be writable only by users who are trusted with the
//! analysis results.
//!
//! To keep it that way by default, everything the store creates is private to its
//! owner on Unix: directories are created with mode `0700` and files with mode `0600`,
//! whatever the process umask allows. The store does not change the mode of a root
//! directory, or of anything else, that already exists.
//!
//! # Layout
//!
//! The root path is resolved once, when the store is opened. A root that does not
//! exist is created, with its parents. A root that is a symlink to a directory is
//! followed. A root that is a file, or a symlink to one, is
//! [`StoreError::RootNotDirectory`]; a symlink to nothing is [`StoreError::Root`],
//! because the store does not create a directory at the far end of a link. A root that
//! has become read-only still opens and serves reads if its lock file and `tmp/`
//! already exist; writes then fail only where a new directory is needed.
//!
//! Under the store root: `LOCK`, the lock file; `tmp/`, in-flight temp files; and one
//! directory per two-hex-digit prefix holding the records whose key starts with it,
//! each named by the key's 64 hex digits. The store creates, reads, and deletes nothing
//! else. Other files in the root are ignored.
//!
//! # Writes
//!
//! [`Store::put`] writes a uniquely named temp file in `tmp/`, flushes it, renames it
//! over the record path, and flushes the record's directory. `tmp/` is inside the root,
//! so it is on the same file system and the rename is atomic: a concurrent reader sees
//! the old record or the new one, and tests check that under racing writers.
//!
//! The write order is designed to give the same across a crash: the old record or the
//! new one, never a torn one. For a key with no record yet there is a third outcome,
//! no record at all plus a stray temp file, which the next cleanup removes. No test
//! crashes a process or cuts power, and removing a flush changes nothing a test can
//! observe, so the flush steps are verified by review, not by a test.
//!
//! Keeping temp files in one directory, instead of
//! beside each record, means cleanup looks at a single directory that only the store
//! writes to, however many records exist.
//!
//! A writer holds an exclusive lock on its temp file from creation until the rename.
//! That lock, not the file's name or age, is what marks a temp file as in use; the
//! kernel releases it when the writer exits or dies.
//!
//! Writing a key twice with the same payload writes identical bytes, so it is
//! idempotent. Writing a key with a *different* payload replaces the record: **the last
//! complete write wins**. Rejecting it instead would need a read-compare-write under an
//! exclusive lock, and it would block the one case that must work, which is
//! overwriting a record that is corrupt or from another version. It cannot corrupt
//! anything, because the replacement is a whole verified record moved in by one rename.
//! Two different payloads for one key mean the caller's key is incomplete or its
//! computation is not deterministic; that is the caller's bug to detect, and the
//! Phase B differential harness is what looks for it.
//!
//! # Cleanup
//!
//! Every [`Store::open`] removes temp files that no running writer owns, whether or
//! not other stores are open. That is safe beside running writers because of the
//! per-file locks, and it means a long-lived process holding the store open does not
//! stop the debris of crashed writers from being collected.
//!
//! Cleanup deletes exactly this: an entry directly inside `tmp/` whose name is
//! `<digits>-<digits>` (the only names the store generates), that is a regular file,
//! and whose lock can be taken. It does not enter any other directory and does not
//! delete anything with another name or type. If `tmp` is a symlink or a file when the
//! store is opened, the open is refused; that is checked at open time only, so it is
//! not a defense against someone who can change the store directory later (see "Who
//! is trusted").
//!
//! A writer can lose its temp file to another opener's cleanup in the instant between
//! creating it and locking it. `put` notices, because the name no longer leads to the
//! file it wrote, and writes it again, up to a fixed number of times before reporting
//! [`StoreError::TempRemoved`]. If `tmp/` itself is deleted while a store is open, the
//! next write creates it again.
//!
//! # The store lock
//!
//! The store has one lock file, `LOCK`, locked with `std::fs::File::lock` and friends.
//! Every open [`Store`] holds it **shared** for its whole life, so readers and writers
//! never wait for each other: writers cannot collide (unique temp names, atomic
//! rename) and readers verify what they read.
//!
//! Nothing in this module takes the lock exclusive, and nothing here depends on it for
//! correctness: cleanup relies on the per-file locks instead. It is kept because it is
//! the only way for later maintenance that removes or rewrites records (garbage
//! collection, deleting a store) to know that no store is open: such maintenance takes
//! the lock **exclusive**, and an opener waits until it is released. Adding the lock
//! only when that maintenance arrives would not work, since stores built before then
//! would not hold it.
//!
//! `LOCK` must not be deleted or replaced while any process has the store open. If it
//! is, later openers lock a different file from the one the running stores hold, and
//! exclusive maintenance could then run beside them. An opener checks that the file it
//! locked is still the one at the lock path and starts over if not, a fixed number of
//! times before reporting [`StoreError::LockReplaced`]. Reads, writes, and cleanup are
//! unaffected by a replaced lock file.
//!
//! # Known limits
//!
//! * Durability of a new shard directory: the root is flushed after a shard is created
//!   and the shard after a record is moved in, but a power loss between the two can lose
//!   the newest record. It then reads as a miss and is rebuilt.
//! * Flushing a directory is done on Unix only. Elsewhere the rename is the last step.
//! * Every write costs two flushes, one for the file and one for its directory.
//!
//! # Why plain files and not redb
//!
//! Recommendation: **plain files**, as built here. redb is not a dependency.
//!
//! What redb 5.0.1 would add: one file instead of many, multi-key ACID transactions
//! with MVCC readers, range scans over ordered keys, and its own page checksums.
//!
//! Does it memory-map its file? No. Checked in the published `redb-5.0.1` crate
//! source: no memory-mapping call or crate appears anywhere in `src/` or its manifest;
//! the file backends do positioned reads and writes (`pread`/`pwrite`, or `std` file
//! I/O in the fallback backend) into redb's own page cache; and its changelog records
//! the memory-mapped backend being removed in 0.14.0. So the "zero live memory maps"
//! rule does not rule redb out.
//!
//! Cost: one new crate, `MIT OR Apache-2.0` (allowed), whose only non-optional
//! dependency is `libc` on Linux, Apple, and WASI targets (already in the lockfile). Its
//! declared minimum Rust is 1.90, under our 1.98 floor. It is about 43,000 lines with
//! `unsafe` blocks (hand-written locks, SIMD hashing, raw `fcntl`), in a workspace
//! whose own code forbids `unsafe`.
//!
//! Why it is still not worth it here:
//!
//! * The workload is whole-value get and put by a 32-byte key. Nothing needs a range
//!   scan or a multi-key transaction, and one record is already replaced atomically by
//!   a rename.
//! * redb allows one write transaction at a time per database, in every one of its
//!   concurrency modes (its `docs/design.md`), so parallel analysis workers would queue
//!   to write. Here they write independent files under a shared lock.
//! * redb's checksums are XXH3-128, which its design notes call non-cryptographic and
//!   which exist to detect torn commits. The BLAKE3-on-every-read rule would still need
//!   this envelope around each value, so redb would replace the file layer and none of
//!   the verification.
//! * Its file format is a second on-disk format we would have to version and rebuild
//!   across, and damage is no longer confined to one record's file.
//! * It would fix the persistence format before the query engine that will use this
//!   store has been chosen. Plain files commit to nothing: the layout is a directory of
//!   self-describing records.
//!
//! When to revisit: if profiling shows directory or inode overhead with millions of
//! small records, or a later step needs atomic multi-record commits. The API here
//! (`get`, `put`, `get_or_rebuild` over opaque bytes) can be reimplemented over redb
//! without changing callers.

mod envelope;
mod store;

pub use envelope::{
    AnalyzerVersion, AnalyzerVersionTooLong, InvalidReason, MAGIC, MAX_ANALYZER_VERSION_BYTES,
    SCHEMA, decode, encode,
};
pub use store::{DEFAULT_MAX_PAYLOAD_BYTES, Lookup, Store, StoreError};
