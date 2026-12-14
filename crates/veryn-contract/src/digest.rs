use veryn_core::canon::{ToCanonical, ValueWriter, Written, to_compact_string};
use veryn_core::id::ContentDigest;

use crate::{Contract, Kind, Target};

pub const CONTRACT_CONTEXT: &str = "veryn 2026-12 contract v0";
pub const CONTRACT_FILE_CONTEXT: &str = "veryn 2026-12 contract file v0";

veryn_core::canonical_unit_enum!(Kind {
    Allowed => "allowed", Preserved => "preserved", Required => "required", Assumption => "assumption"
});
veryn_core::canonical_struct!(Target {
    action,
    pred,
    callee,
    function
});

struct Semantics<'a>(&'a Contract);

impl ToCanonical for Semantics<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|obj| {
            obj.field("id", &self.0.id);
            obj.field("kind", &self.0.kind);
            obj.field("statement", &self.0.statement);
            obj.field("target", &self.0.target);
        })
    }
}

struct Pair<'a>(&'a str, ContentDigest);

impl ToCanonical for Pair<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.array(|a| {
            a.element(self.0);
            a.element(&self.1);
        })
    }
}

fn derive(context: &str, value: &impl ToCanonical) -> ContentDigest {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    hasher.update(to_compact_string(value).as_bytes());
    ContentDigest::from_bytes(*hasher.finalize().as_bytes())
}

/// Only the contract's semantics contribute to its identity, not its lifecycle.
pub fn contract_digest(contract: &Contract) -> ContentDigest {
    derive(CONTRACT_CONTEXT, &Semantics(contract))
}

pub fn invalidates(old: &Contract, new: &Contract) -> bool {
    contract_digest(old) != contract_digest(new)
}

/// Hashes pairs of IDs and semantic digests in ID order. Lifecycle changes
/// affect neither the individual contracts' digests nor this file digest.
pub fn file_digest(contracts: &[Contract]) -> ContentDigest {
    let mut pairs: Vec<_> = contracts
        .iter()
        .map(|c| Pair(&c.id, contract_digest(c)))
        .collect();
    pairs.sort_unstable_by_key(|pair| (pair.0, pair.1));
    derive(CONTRACT_FILE_CONTEXT, &pairs)
}
