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

mod envelope;

pub use envelope::{
    AnalyzerVersion, AnalyzerVersionTooLong, InvalidReason, MAGIC, MAX_ANALYZER_VERSION_BYTES,
    SCHEMA, decode, encode, header_len,
};
