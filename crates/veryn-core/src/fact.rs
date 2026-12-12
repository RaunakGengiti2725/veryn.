//! Language-neutral permission predicates, invalidations and possible effects.

/// A built-in predicate or a policy-defined name. Arguments belong to a particular analysis.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PredicateKind {
    Allowed,
    Authenticated,
    MemberOf,
    Equal,
    WithinRoot,
    InTx,
    Custom(String),
}

/// Events a derivation can be sensitive to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InvalidationKind {
    /// Vocabulary only. Policy never emits this trigger and no kill matches it.
    /// Reassignment changes the value named by the local.
    Reassign,
    /// Any field (`None`) or one named field.
    FieldWrite(Option<String>),
    Await,
    AliasMutation,
}

/// Informational union over possible effects. Bits 6–15 are reserved.
/// This mask cannot establish a fact or identify an analysis result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MayEffectMask(pub u16);

impl MayEffectMask {
    pub const DB_READ: Self = Self(1 << 0);
    pub const DB_WRITE: Self = Self(1 << 1);
    pub const EXTERNAL_IO: Self = Self(1 << 2);
    pub const FS_WRITE: Self = Self(1 << 3);
    pub const GUARD_CALL: Self = Self(1 << 4);
    pub const OPAQUE_CALL: Self = Self(1 << 5);
}

impl std::ops::BitOr for MayEffectMask {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}
