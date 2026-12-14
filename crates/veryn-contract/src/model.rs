use serde::Deserialize;
use veryn_core::id::{ContentDigest, SemanticKey};

pub type RuleId = String;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    pub id: String,
    pub kind: Kind,
    pub statement: String,
    pub target: Target,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Allowed,
    Preserved,
    Required,
    Assumption,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub action: Option<String>,
    pub pred: Option<String>,
    pub callee: Option<String>,
    pub function: Option<SemanticKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Candidate,
    Reviewed,
    Enforced,
    #[serde(rename = "checked")]
    CheckedAtRevision,
    Invalidated,
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Review {
    /// Schema 0 treats `at` as nonempty text, not a timestamp.
    Human {
        by: String,
        at: String,
    },
    Rule(RuleId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub status: Status,
    pub review: Option<Review>,
    pub checked: Option<ContentDigest>,
    pub invalidated: Option<String>,
}
