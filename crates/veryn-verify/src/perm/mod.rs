//! Forward permission analysis over one value-numbered function.
//! Only entries in [`State::facts`] are proofs. [`State::unsupported`] records
//! possible dependencies that the current model cannot discharge.

mod beside;
pub mod closure;
pub mod compile;
pub mod dm;
mod finally;
mod given;
mod loader;
pub mod must;
mod straight;
pub mod transfer;
pub mod verdict;

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;

use crate::policy::ArgRole;
use crate::vn::ValueId;

/// A value in this function or a literal in a policy atom.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Argument {
    Value(ValueId),
    Const(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FactKey {
    pub predicate: PredicateKind,
    pub args: Vec<Argument>,
}

/// Single-premise implications inherit their premise's origin. A join
/// flattens origins so the key stays finite even around a back edge.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OriginKey {
    Guard(SiteKey),
    Loader(SiteKey),
    Join(BTreeSet<SiteKey>),
}

pub type Triggers = BTreeSet<InvalidationKind>;
pub type Derivations = BTreeMap<OriginKey, Triggers>;
pub type Facts = BTreeMap<FactKey, Derivations>;

/// A possible dependency, including the guard site needed to inspect the rule.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unsupported {
    /// A guard, predicate, implication or exemption from clobbering needs context.
    Context { site: SiteKey, fact: FactKey },
    /// The call rule itself has a context requirement, even if no fact
    /// was live when it ran. Its site lets a consumer check relevance.
    ConditionalCall { site: SiteKey },
    /// An unavailable loader key matters only on paths that use its result.
    LoaderKey { site: SiteKey },
    /// No argument at that position or no known current projection.
    Unbound { site: SiteKey, role: ArgRole },
    /// The guard call carries a literal action, and this permission names a
    /// different one. The fact is withheld; a consumer reports the mismatch.
    ActionMismatch { site: SiteKey, fact: FactKey },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Each key has at least one live derivation.
    pub facts: Facts,
    /// Joined by union. This history tracks what may have been relied on,
    /// independently of whether a particular proof survived.
    pub unsupported: BTreeSet<Unsupported>,
}
