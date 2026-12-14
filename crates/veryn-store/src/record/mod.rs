//! Immutable records on plain files, looked up by key and verified on every read
//! (IMPLEMENTATION_PLAN.md Phase B, B2).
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
//! [`Lookup::Invalid`] and is not opened, so the store never reads outside its root. The
//! file's size is checked against the store's limit before a byte is read, and the read
//! itself is bounded, so a hostile file cannot make the store allocate more than the
//! limit. Bytes are read once into memory through `File`; nothing is memory-mapped.
//! The checks before the open can be raced by someone who can write to the store
//! directory; the size and file-type checks are repeated on the open handle, and the
//! digest check does not depend on the path at all.
//!
//! # Layout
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
//! so it is on the same file system and the rename is atomic: a reader or a crash sees
//! the old record or the new one. Keeping temp files in one directory, instead of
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
//! # Locking and cleanup
//!
//! The store has one lock file, `LOCK`, locked with `std::fs::File::lock` and friends.
//!
//! * Every open [`Store`] holds the lock **shared** for its whole life. Readers and
//!   writers both run under the shared lock and never wait for each other: writers
//!   cannot collide (unique temp names, atomic rename) and readers verify what they
//!   read.
//! * The lock is taken **exclusive** only inside [`Store::open`], without waiting, to
//!   learn that nobody else has the store open. Only then does the open clean up. If
//!   the store is in use, the open skips the cleanup and proceeds.
//!
//! So the lock does not serialize access; it answers "is anyone else here?" for
//! maintenance. Later maintenance that removes records (garbage collection) must take
//! it exclusive in the same way.
//!
//! Cleanup deletes exactly this: an entry directly inside `tmp/` whose name is
//! `<digits>-<digits>` (the only names the store generates), that is a regular file,
//! and whose lock can be taken. It does not enter any other directory, does not follow
//! symlinks, and does not delete anything with another name or type. If `tmp` itself is
//! a symlink or a file, the store refuses to open.
//!
//! `LOCK` must not be deleted or replaced while any process has the store open. If it
//! is, a later opener locks a different file from the one the running stores hold, so
//! it believes it is alone and runs cleanup while they are writing. Nothing is
//! corrupted and no record is lost: the per-file locks keep cleanup away from temp
//! files in use, and a writer whose temp file disappears anyway (it can be deleted in
//! the instant between its creation and its lock) writes it again, up to a fixed number
//! of times before reporting [`StoreError::TempRemoved`]. An opener also checks that
//! the file it locked is still the one at the lock path, and starts over if not.
//!
//! # Plain files or redb (decision L7)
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
//! dependency is `libc` on Linux and Apple targets (already in the lockfile). Its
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
//! * It commits the persistence format before the query-engine decision (B0). Plain
//!   files commit to nothing: the layout is a directory of self-describing records.
//!
//! When to revisit: if profiling shows directory or inode overhead with millions of
//! small records, or a later step needs atomic multi-record commits. The API here
//! (`get`, `put`, `get_or_rebuild` over opaque bytes) can be reimplemented over redb
//! without changing callers.

mod envelope;
mod store;

pub use envelope::{
    AnalyzerVersion, AnalyzerVersionTooLong, InvalidReason, MAGIC, MAX_ANALYZER_VERSION_BYTES,
    SCHEMA, decode, encode, header_len,
};
pub use store::{DEFAULT_MAX_PAYLOAD_BYTES, Lookup, Store, StoreError};
