//! veryn-lang: language frontends (pre-scan, TS/JS via Oxc, SQL via sqlparser, and
//! Python from A13) that lower source into the shared, owned IR.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod frontend;
pub mod graph;
pub mod links;
pub mod prescan;
pub mod renames;
pub mod resolve;
pub mod shared;
pub mod sql;
pub mod symbols;
pub mod ts;
pub mod universal;
