//! Stable identity is independent of the program values and evidence observed
//! in one run. Value labels are retained solely for explaining this run.

use super::{EvidenceLedger, TaskState};
use crate::canon::{ToCanonical, ValueWriter, Written};
use crate::fact::PredicateKind;
use crate::id::{ContentDigest, ObligationId, SemanticKey, SiteKey};
use std::collections::BTreeSet;

impl ToCanonical for PredicateKind {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(match self {
            Self::Allowed => "Allowed",
            Self::Authenticated => "Authenticated",
            Self::MemberOf => "MemberOf",
            Self::Equal => "Equal",
            Self::WithinRoot => "WithinRoot",
            Self::InTx => "InTx",
            Self::Custom(name) => name,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StableRequirement {
    pub pred: PredicateKind,
    pub action: String,
    pub principal_role: String,
    pub resource_binding: String,
}
crate::canonical_struct!(StableRequirement {
    pred,
    action,
    principal_role,
    resource_binding
});

/// Exactly the three inputs of the domain-separated obligation digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obligation {
    pub slice_root: SemanticKey,
    pub site: SiteKey,
    pub stable_requirement: StableRequirement,
}
crate::canonical_struct!(Obligation {
    slice_root,
    site,
    stable_requirement
});

impl Obligation {
    pub fn id(&self) -> ObligationId {
        ObligationId::derive(self)
    }
}

/// Display form of the current requirement. An unavailable binding remains
/// absent, including when unknown control flow prevented value numbering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub pred: PredicateKind,
    pub principal: Option<String>,
    pub action: String,
    pub resource: Option<String>,
    pub candidates: BTreeSet<String>,
}
crate::canonical_struct!(Requirement {
    pred,
    principal,
    action,
    resource,
    candidates
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerificationTask {
    pub id: ObligationId,
    pub obligation: Obligation,
    pub requirement: Requirement,
    pub policy_version: ContentDigest,
    pub state: TaskState,
    pub ledger: EvidenceLedger,
}

impl ToCanonical for VerificationTask {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| {
            members.field("id", &self.id);
            members.field("obligation", &self.obligation);
            members.field("requirement", &self.requirement);
            members.field("policy_version", &self.policy_version);
            members.field("state", &self.state);
            members.field(
                "evidence_log",
                &self.ledger.evidence_log().collect::<Vec<_>>(),
            );
            members.field("advisories", &self.ledger.advisories().collect::<Vec<_>>());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canon::to_compact_string;
    use crate::id::{RepoPath, SiteKind};

    #[test]
    fn obligation_hashes_only_the_canonical_stable_inputs() {
        let root = SemanticKey::new(RepoPath::new("a.ts").unwrap(), "f", 0).unwrap();
        let mut obligation = Obligation {
            site: SiteKey::new(root.clone(), SiteKind::Sink, "save", 0),
            slice_root: root,
            stable_requirement: StableRequirement {
                pred: PredicateKind::Allowed,
                action: "update".into(),
                principal_role: "param:0".into(),
                resource_binding: "arg-role:arg:1.id".into(),
            },
        };
        assert_eq!(
            to_compact_string(&obligation),
            r#"{"slice_root":{"repo_path":"a.ts","qualified_symbol":"f","disambiguator":0},"site":{"function":{"repo_path":"a.ts","qualified_symbol":"f","disambiguator":0},"kind":"sink","callee_hint":"save","ordinal":0},"stable_requirement":{"pred":"Allowed","action":"update","principal_role":"param:0","resource_binding":"arg-role:arg:1.id"}}"#
        );
        let id = obligation.id();
        assert_eq!(id, ObligationId::derive(&obligation));
        obligation.stable_requirement.action = "delete".into();
        assert_ne!(id, obligation.id());
    }
}
