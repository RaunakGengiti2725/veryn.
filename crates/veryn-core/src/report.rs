//! Owned cold-analysis report. Source coordinates and explanations are
//! presentation data, separate from the stable obligation identity.
pub mod project;

use crate::canon::{ToCanonical, ValueWriter, Written, to_compact_string};
use crate::evidence::{CheckerId, Location, UnknownCause};
use crate::id::{ContentDigest, RepoPath, SemanticKey, SiteKey};
use crate::ir::Callee;
use crate::snapshot::{CapturedPath, SkipReason};
use crate::task::VerificationTask;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Bounds {
    pub max_transfers_per_fn: u64,
    pub max_dm_states: u64,
    pub max_scc_iters: u32,
    pub depth_cap: u32,
    pub vn_max_rounds: u32,
    pub prescan_max_bytes: u64,
    pub prescan_max_depth: u64,
    pub prescan_max_tokens: u64,
}
crate::canonical_struct!(Bounds {
    max_transfers_per_fn,
    max_dm_states,
    max_scc_iters,
    depth_cap,
    vn_max_rounds,
    prescan_max_bytes,
    prescan_max_depth,
    prescan_max_tokens
});

/// The complete analysis configuration, including active rules even if no
/// matching sites were found. Its compact encoding identifies fresh evidence.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub snapshot: ContentDigest,
    pub parser_ir_version: u32,
    pub resolver_config_hash: String,
    pub package_resolution_hash: String,
    pub framework_pack_versions: BTreeSet<String>,
    pub policy_version: ContentDigest,
    pub rule_versions: BTreeSet<CheckerId>,
    pub bounds: Bounds,
}
crate::canonical_struct!(Inputs {
    snapshot,
    parser_ir_version,
    resolver_config_hash,
    package_resolution_hash,
    framework_pack_versions,
    policy_version,
    rule_versions,
    bounds
});
impl Inputs {
    pub fn digest(&self) -> ContentDigest {
        ContentDigest::of_bytes(to_compact_string(self).as_bytes())
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Taint {
    pub cause: UnknownCause,
    pub at: Location,
    pub site: Option<SiteKey>,
    pub reached: BTreeSet<String>,
}
crate::canonical_struct!(Taint {
    cause,
    at,
    site,
    reached
});

#[derive(Debug)]
pub struct Finding {
    pub task: VerificationTask,
    pub at: Location,
    pub taints: BTreeSet<Taint>,
}

struct Site<'a>(&'a SiteKey, &'a Location);
impl ToCanonical for Site<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("kind", &self.0.kind());
            o.field("callee_hint", self.0.callee_hint());
            o.field("ordinal", &self.0.ordinal());
            o.field("at", self.1);
        })
    }
}

impl ToCanonical for Finding {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let task = &self.task;
        let obligation = &task.obligation;
        let mut evidence: Vec<_> = task.ledger.evidence_log().collect();
        evidence.sort_by_key(|e| (&e.body().checker, e.body().class.as_str(), e.id()));
        out.object(|o| {
            o.field("id", &task.id);
            o.field("stable_requirement", &obligation.stable_requirement);
            o.field("requirement", &task.requirement);
            o.field("slice_root", &obligation.slice_root);
            o.field("site", &Site(&obligation.site, &self.at));
            o.field("state", &task.state);
            o.field("evidence", &evidence);
            o.field("taints", &self.taints);
        })
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Coverage {
    Complete,
    Partial,
    Unknown,
}
crate::canonical_unit_enum!(Coverage { Complete => "Complete", Partial => "Partial", Unknown => "Unknown" });

#[derive(Debug)]
pub struct Function {
    pub key: SemanticKey,
    pub coverage: Coverage,
}
crate::canonical_struct!(Function { key, coverage });

#[derive(Debug)]
pub struct Skipped {
    pub path: CapturedPath,
    pub reason: SkipReason,
}
crate::canonical_struct!(Skipped { path, reason });

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Unmodeled {
    pub site: SiteKey,
    pub at: Location,
}
crate::canonical_struct!(Unmodeled { site, at });

#[derive(Debug, Default)]
pub struct Inventory {
    pub files: Vec<RepoPath>,
    pub skipped_files: Vec<Skipped>,
    pub excluded_dirs: BTreeSet<CapturedPath>,
    pub unmodeled_sinks: BTreeSet<Unmodeled>,
    pub unknown_functions: BTreeSet<SemanticKey>,
    /// The policy callee that each matched sink call was matched to. Not part of the
    /// written report: a project run reads it to find sink entries that match no call.
    pub matched_sinks: BTreeMap<SiteKey, PolicyCallee>,
    /// Calls that the shared route matched to no sink and gave no finding, except calls
    /// of a function of the file. Not part of the written report: a project run reads
    /// it to find calls that may be a sink.
    pub open_calls: Vec<OpenCall>,
}
impl crate::canon::ToCanonical for Inventory {
    fn write_canonical(&self, out: crate::canon::ValueWriter<'_>) -> crate::canon::Written {
        let Self {
            files,
            skipped_files,
            excluded_dirs,
            unmodeled_sinks,
            unknown_functions,
            matched_sinks: _,
            open_calls: _,
        } = self;
        out.object(|m| {
            m.field("files", files);
            m.field("skipped_files", skipped_files);
            m.field("excluded_dirs", excluded_dirs);
            m.field("unmodeled_sinks", unmodeled_sinks);
            m.field("unknown_functions", unknown_functions);
        })
    }
}

/// A call without a finding, with the name that the source writes. `target` is the
/// import that it names, if that is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenCall {
    pub at: Location,
    pub name: String,
    pub target: Option<Callee>,
}

/// The callee of a policy entry in its parts. Joined with dots, two different callees
/// can read the same.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PolicyCallee {
    pub import: String,
    pub name: String,
    pub method: Option<String>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Unknown {
    pub path: RepoPath,
    pub cause: UnknownCause,
    pub function: Option<SemanticKey>,
    pub at: Option<Location>,
}
crate::canonical_struct!(Unknown {
    path,
    cause,
    function,
    at
});

#[derive(Debug)]
pub struct Report {
    pub inputs: Inputs,
    pub obligations: Vec<Finding>,
    pub functions: Vec<Function>,
    pub coverage: Inventory,
    pub unknowns: BTreeSet<Unknown>,
}

impl Report {
    pub fn sort(&mut self) {
        self.functions.sort_by(|a, b| a.key.cmp(&b.key));
        self.obligations.sort_by(|a, b| {
            let a = &a.task;
            let b = &b.task;
            (&a.obligation.slice_root, &a.obligation.site, a.id).cmp(&(
                &b.obligation.slice_root,
                &b.obligation.site,
                b.id,
            ))
        });
    }
}

struct Analyzer {
    ir_version: u32,
}
impl ToCanonical for Analyzer {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("name", "veryn-cold");
            o.field("version", env!("CARGO_PKG_VERSION"));
            o.field("ir_version", &self.ir_version);
            o.field(
                "deps",
                &std::collections::BTreeMap::from([("oxc", "0.162.0")]),
            );
        })
    }
}

impl ToCanonical for Report {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("schema", "veryn.analysis/0");
            o.field(
                "analyzer",
                &Analyzer {
                    ir_version: self.inputs.parser_ir_version,
                },
            );
            o.field("inputs", &self.inputs);
            o.field("obligations", &self.obligations);
            o.field("functions", &self.functions);
            o.field("coverage", &self.coverage);
            o.field("unknowns", &self.unknowns);
        })
    }
}
