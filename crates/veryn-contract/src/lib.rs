//! Schema 0 contract documents. After parsing, call [`check_status`] with the
//! caller's approved rules before relying on an enforcement claim.

mod digest;
mod lifecycle;
mod model;
mod parse;

pub use digest::{
    CONTRACT_CONTEXT, CONTRACT_FILE_CONTEXT, contract_digest, file_digest, invalidates,
};
pub use lifecycle::{Event, TransitionError, check_status, transition};
pub use model::{Contract, Kind, Review, RuleId, State, Status, Target};
pub use parse::{ParseError, format_semantic_key, parse, parse_semantic_key};
