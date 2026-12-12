//! Closed v0 schema for the TypeScript corpus. A required null is distinct
//! from a missing field. No ignored fields, including in empty collections.
use serde::{Deserialize, Deserializer};

fn required<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    T::deserialize(d)
}

// Derived struct readers also accept sequences. Enter through a map-only
// visitor so positional arrays cannot stand in for any object in the report.
struct Object<T>(std::marker::PhantomData<T>);

impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
    type Value = T;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
        T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
    }
}

macro_rules! record {
    ($name:ident { $($field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name {
            $(pub $field: $ty,)*
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Fields {
                    $(#[serde(deserialize_with = "required")] $field: $ty,)*
                }
                let Fields { $($field,)* } = d.deserialize_map(Object(std::marker::PhantomData))?;
                Ok(Self { $($field,)* })
            }
        }
    }
}

record!(Document {
    schema: String,
    analyzer: Analyzer,
    inputs: Inputs,
    obligations: Vec<Finding>,
    functions: Vec<Function>,
    coverage: Inventory,
    unknowns: Vec<Diagnostic>,
});
record!(Analyzer {
    name: String,
    version: String,
    ir_version: u32,
    deps: Deps,
});
record!(Deps { oxc: String });
record!(Inputs {
    snapshot: String,
    parser_ir_version: u32,
    resolver_config_hash: String,
    package_resolution_hash: String,
    framework_pack_versions: Vec<String>,
    policy_version: String,
    rule_versions: Vec<String>,
    bounds: Bounds,
});
record!(Bounds {
    max_transfers_per_fn: u64,
    max_dm_states: u64,
    max_scc_iters: u32,
    depth_cap: u32,
    vn_max_rounds: u32,
    prescan_max_bytes: u64,
    prescan_max_depth: u64,
    prescan_max_tokens: u64,
});
record!(Inventory {
    files: Vec<String>,
    skipped_files: Vec<Skipped>,
    excluded_dirs: Vec<String>,
    unmodeled_sinks: Vec<Unmodeled>,
    unknown_functions: Vec<Key>,
});
record!(Skipped {
    path: String,
    reason: String,
});
record!(Unmodeled {
    site: Site,
    at: String,
});
record!(Function {
    key: Key,
    coverage: String,
});
record!(Key {
    repo_path: String,
    qualified_symbol: String,
    disambiguator: u32,
});
record!(Diagnostic {
    path: String,
    cause: String,
    function: Option<Key>,
    at: Option<String>,
});
record!(Finding {
    id: String,
    stable_requirement: Stable,
    requirement: Need,
    slice_root: Key,
    site: Sink,
    state: State,
    evidence: Vec<Evidence>,
    taints: Vec<Taint>,
});
record!(Stable {
    pred: String,
    action: String,
    principal_role: String,
    resource_binding: String,
});
record!(Need {
    pred: String,
    principal: Option<String>,
    action: String,
    resource: Option<String>,
    candidates: Vec<String>,
});
record!(Sink {
    kind: String,
    callee_hint: String,
    ordinal: u32,
    at: String,
});
record!(Site {
    function: Key,
    kind: String,
    callee_hint: String,
    ordinal: u32,
});
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub enum State {
    Resolved(String),
    Unknown(Vec<String>),
}
record!(Evidence {
    id: String,
    obligation: String,
    class: String,
    checker: String,
    inputs_digest: String,
    assumptions: Vec<String>,
    assumption_checks: Empty,
    bounds: (),
    witness_extent: (),
    witness_trace: (),
    coverage: String,
    fact_origins: Vec<Origin>,
    path_witness: Option<Witness>,
    near_misses: Vec<Miss>,
    unknown_causes: Vec<String>,
});
record!(Empty {});
record!(Origin {
    at: String,
    site: Site,
    fact: String,
});
record!(Witness {
    steps: Vec<Step>,
});
record!(Step {
    at: String,
    note: String,
});
record!(Miss {
    at: String,
    guard: Site,
    covers: String,
});
record!(Taint {
    cause: String,
    at: String,
    site: Option<Site>,
    reached: Vec<String>,
});

pub fn key(path: &str, name: &str) -> Key {
    Key {
        repo_path: path.into(),
        qualified_symbol: name.into(),
        disambiguator: 0,
    }
}
pub fn site(root: &Key, kind: &str, name: &str) -> Site {
    Site {
        function: root.clone(),
        kind: kind.into(),
        callee_hint: name.into(),
        ordinal: 0,
    }
}
