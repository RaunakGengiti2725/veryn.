//! What `veryn analyze` answers for the conformance cases. The table is the reviewed result;
//! `conformance_command_line.rs` measures it, and the texts of both READMEs are made from it.

use std::fmt::Write;

const OPAQUE: &str = "Unknown(OpaqueCall)";
const DYNAMIC: &str = "Unknown(DynamicCall,OpaqueCall)";
const LOOP: &str = "Unknown(MayMutation)";

/// The scenarios of every language, as many as the matrix has rows.
pub const SCENARIOS: usize = 20;

/// A language, and each scenario whose answer is not the expected one, with that answer.
pub struct Language {
    pub grammar: &'static str,
    pub differ: &'static [(&'static str, &'static str)],
}

const JAVASCRIPT: &[(&str, &str)] = &[
    ("dynamic_call", DYNAMIC),
    ("failure_swallowed", OPAQUE),
    ("loader_equal", OPAQUE),
    ("loader_other", OPAQUE),
    ("one_arm", OPAQUE),
    ("rebound", OPAQUE),
    ("sql_wrong_key", OPAQUE),
    ("stable_loop", LOOP),
    ("wrong_principal", OPAQUE),
    ("wrong_resource", OPAQUE),
];

const PYTHON: &[(&str, &str)] = &[
    ("dynamic_call", DYNAMIC),
    ("failure_exits", "Unknown(ContextUnsupported)"),
    (
        "failure_swallowed",
        "Unknown(OpaqueCall,UnsupportedConstruct)",
    ),
    ("loader_equal", OPAQUE),
    ("loader_other", OPAQUE),
    ("one_arm", OPAQUE),
    ("rebound", OPAQUE),
    ("sql_wrong_key", OPAQUE),
    ("stable_loop", LOOP),
    ("wrong_principal", OPAQUE),
    ("wrong_resource", OPAQUE),
];

/// Java is not here: the command line makes no obligation for it.
pub const LANGUAGES: [Language; 4] = [
    Language {
        grammar: "typescript",
        differ: &[("stable_loop", LOOP)],
    },
    Language {
        grammar: "tsx",
        differ: JAVASCRIPT,
    },
    Language {
        grammar: "javascript",
        differ: JAVASCRIPT,
    },
    Language {
        grammar: "python",
        differ: PYTHON,
    },
];

/// The paragraph below the lane table of the main README.
pub fn paragraph() -> String {
    let mut out = String::from(
        "The matrix tests the shared analysis in the test harness, with a test policy. \
         It is no statement about `veryn analyze`, which can answer Unknown for the same file. \
         For TSX, JavaScript and Python the command line needs guards and sinks with `lang` and `module`. \
         With such a policy it gives the expected answer for",
    );
    for (i, language) in LANGUAGES.iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        let count = SCENARIOS - language.differ.len();
        write!(
            out,
            "{comma} {count} of {SCENARIOS} in {}",
            language.grammar
        )
        .unwrap();
    }
    out.push_str(
        ". It establishes none of the wrong examples, but in TSX, JavaScript and Python \
         it reports seven of them as Unknown and not as a finding. \
         For Java it checks no permission. \
         See [each scenario that differs](fixtures/conformance/README.md#command-line).\n",
    );
    out
}

/// The table of the conformance README.
pub fn table() -> String {
    let mut out = String::from("| Scenario |");
    for language in &LANGUAGES {
        write!(out, " {} |", language.grammar).unwrap();
    }
    writeln!(out, "\n| --- |{}", " --- |".repeat(LANGUAGES.len())).unwrap();
    let mut ids: Vec<&str> = LANGUAGES
        .iter()
        .flat_map(|language| language.differ.iter().map(|(id, _)| *id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        write!(out, "| `{id}` |").unwrap();
        for language in &LANGUAGES {
            match language.differ.iter().find(|(other, _)| *other == id) {
                Some((_, answer)) => write!(out, " `{answer}` |").unwrap(),
                None => out.push_str(" as expected |"),
            }
        }
        out.push('\n');
    }
    out
}
