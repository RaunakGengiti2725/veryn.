//! Memory-only corpus mutations. Each one must be rejected for its own reason.
//! Nothing is written to disk.

use std::collections::BTreeMap;

pub(super) type Corpus = BTreeMap<String, Vec<u8>>;

/// A named mutation and a fragment of the error it must produce.
pub(super) struct Mutation {
    pub(super) name: &'static str,
    pub(super) apply: fn(&mut Corpus),
    pub(super) error: &'static str,
}

fn text(corpus: &Corpus, path: &str) -> String {
    let bytes = corpus
        .get(path)
        .unwrap_or_else(|| panic!("no {path} in corpus"));
    String::from_utf8(bytes.clone()).unwrap_or_else(|_| panic!("{path} is not UTF-8"))
}

fn set(corpus: &mut Corpus, path: &str, text: String) {
    corpus.insert(path.to_owned(), text.into_bytes());
}

/// Replace the first occurrence of `old`, which must exist.
fn edit(corpus: &mut Corpus, path: &str, old: &str, new: &str) {
    let t = text(corpus, path);
    assert!(t.contains(old), "mutation setup: {old:?} not in {path}");
    set(corpus, path, t.replacen(old, new, 1));
}

/// Byte range of the `[[case]]` or `[[scenario]]` table whose id is `id`,
/// through the blank line that ends it.
fn block_range(t: &str, id: &str) -> (usize, usize) {
    let marker = format!("\nid = \"{id}\"\n");
    let at = t
        .find(&marker)
        .unwrap_or_else(|| panic!("mutation setup: no row {id}"));
    let start = t[..at]
        .rfind("[[")
        .unwrap_or_else(|| panic!("no table header before {id}"));
    let end = t[at + 1..].find("\n\n").map_or(t.len(), |e| at + 1 + e + 2);
    (start, end)
}

pub(super) fn block(t: &str, id: &str) -> String {
    let (start, end) = block_range(t, id);
    t[start..end].to_owned()
}

/// Edit the row `id` in `path`, applying `f` to its text.
fn edit_row(corpus: &mut Corpus, path: &str, id: &str, f: impl Fn(&str) -> String) {
    let t = text(corpus, path);
    let (start, end) = block_range(&t, id);
    let row = f(&t[start..end]);
    assert_ne!(
        row,
        t[start..end],
        "mutation setup: row {id} in {path} unchanged"
    );
    set(corpus, path, format!("{}{row}{}", &t[..start], &t[end..]));
}

fn remove_row(corpus: &mut Corpus, path: &str, id: &str) {
    let t = text(corpus, path);
    let (start, end) = block_range(&t, id);
    set(corpus, path, format!("{}{}", &t[..start], &t[end..]));
}

fn append_row(corpus: &mut Corpus, path: &str, row: &str) {
    let t = text(corpus, path);
    set(
        corpus,
        path,
        format!("{}\n\n{row}", t.trim_end_matches('\n')),
    );
}

/// Replace `key = <value>` inside one row.
fn set_field(corpus: &mut Corpus, path: &str, id: &str, key: &str, value: &str) {
    edit_row(corpus, path, id, |row| {
        let prefix = format!("\n{key} = ");
        let at = row
            .find(&prefix)
            .unwrap_or_else(|| panic!("no {key} in {id}"));
        let from = at + prefix.len();
        let to = from + row[from..].find('\n').unwrap_or(row.len() - from);
        format!("{}{value}{}", &row[..from], &row[to..])
    });
}

fn get_field(corpus: &Corpus, path: &str, id: &str, key: &str) -> String {
    let row = block(&text(corpus, path), id);
    let prefix = format!("\n{key} = ");
    let at = row
        .find(&prefix)
        .unwrap_or_else(|| panic!("no {key} in {id}"));
    let from = at + prefix.len();
    let to = from + row[from..].find('\n').unwrap_or(row.len() - from);
    row[from..to].to_owned()
}

const SCENARIOS: &str = "scenarios.toml";

/// The TypeScript `straight` terminal line, prefixed with a multibyte comment.
/// `publish` moves from column 3 to column 12; byte 7 is inside `é`.
pub(super) fn multibyte_prefix(corpus: &mut Corpus) {
    edit(
        corpus,
        "typescript/cases.ts",
        "  requirePublisher(user, doc);\n  publish(doc);\n",
        "  requirePublisher(user, doc);\n  /* \u{e9} */ publish(doc);\n",
    );
}

/// The accepted multibyte control: the source edit with correctly moved columns.
pub(super) fn multibyte_control(corpus: &mut Corpus) {
    multibyte_prefix(corpus);
    set_field(
        corpus,
        "typescript/bindings.toml",
        "straight",
        "column",
        "12",
    );
    set_field(
        corpus,
        "typescript/bindings.toml",
        "straight",
        "call_column",
        "12",
    );
}

pub(super) fn all() -> Vec<Mutation> {
    vec![
        // Catalog structure.
        Mutation {
            name: "scenario_duplicate",
            apply: |c| {
                let row = block(&text(c, SCENARIOS), "straight");
                append_row(c, SCENARIOS, &row);
            },
            error: "scenario straight: duplicate id",
        },
        Mutation {
            name: "scenario_skipped",
            apply: |c| remove_row(c, SCENARIOS, "one_arm"),
            error: "invalid control \"one_arm\"",
        },
        Mutation {
            name: "scenario_foreign",
            apply: |c| {
                let row = block(&text(c, SCENARIOS), "straight")
                    .replace("id = \"straight\"", "id = \"straight_extra\"");
                append_row(c, SCENARIOS, &row);
            },
            error: "missing case straight_extra",
        },
        Mutation {
            name: "expectation_changed_consistent",
            apply: |c| {
                edit_row(c, SCENARIOS, "distinct_join", |r| {
                    r.replace("expected = \"Unknown\"", "expected = \"StaticCandidate\"")
                        .replace("causes = [\"JoinApproximation\"]", "causes = []")
                        .replace("evidence = \"none\"", "evidence = \"witness\"")
                        .replace(
                            "controls = [\"both_arms\", \"one_arm\"]",
                            "controls = [\"both_arms\"]",
                        )
                });
            },
            error: "catalog digest",
        },
        Mutation {
            name: "cause_changed_consistent",
            apply: |c| {
                edit_row(c, SCENARIOS, "distinct_join", |r| {
                    r.replace("[\"JoinApproximation\"]", "[\"BudgetExceeded\"]")
                });
            },
            error: "catalog digest",
        },
        Mutation {
            name: "expectation_inconsistent",
            apply: |c| {
                edit_row(c, SCENARIOS, "failure_swallowed", |r| {
                    r.replace(
                        "expected = \"StaticCandidate\"",
                        "expected = \"EstablishedUnderModel\"",
                    )
                });
            },
            error: "inconsistent evidence",
        },
        Mutation {
            name: "known_with_cause",
            apply: |c| {
                edit_row(c, SCENARIOS, "rebound", |r| {
                    r.replace("causes = []", "causes = [\"OpaqueCall\"]")
                })
            },
            error: "must have no causes",
        },
        Mutation {
            name: "unknown_without_cause",
            apply: |c| {
                edit_row(c, SCENARIOS, "sql_nonliteral", |r| {
                    r.replace("[\"UnresolvedSql\"]", "[]")
                })
            },
            error: "Unknown requires its exact causes",
        },
        Mutation {
            name: "foreign_cause",
            apply: |c| {
                edit_row(c, SCENARIOS, "dynamic_call", |r| {
                    r.replace("[\"DynamicCall\"]", "[\"NotACause\"]")
                })
            },
            error: "foreign cause \"NotACause\"",
        },
        Mutation {
            name: "duplicate_cause",
            apply: |c| {
                edit_row(c, SCENARIOS, "dynamic_call", |r| {
                    r.replace("[\"DynamicCall\"]", "[\"DynamicCall\", \"DynamicCall\"]")
                });
            },
            error: "duplicate cause",
        },
        Mutation {
            name: "control_invalid",
            apply: |c| {
                edit(
                    c,
                    SCENARIOS,
                    "controls = [\"loop_rebound\"]",
                    "controls = [\"loop_rebound_missing\"]",
                )
            },
            error: "invalid control \"loop_rebound_missing\"",
        },
        Mutation {
            name: "control_self",
            apply: |c| {
                edit(
                    c,
                    SCENARIOS,
                    "controls = [\"loop_rebound\"]",
                    "controls = [\"stable_loop\", \"loop_rebound\"]",
                )
            },
            error: "cannot control itself",
        },
        Mutation {
            name: "control_duplicate",
            apply: |c| {
                edit(
                    c,
                    SCENARIOS,
                    "controls = [\"loop_rebound\"]",
                    "controls = [\"loop_rebound\", \"loop_rebound\"]",
                )
            },
            error: "duplicate control",
        },
        Mutation {
            name: "control_unpaired",
            apply: |c| {
                edit(
                    c,
                    SCENARIOS,
                    "controls = [\"sql_key\", \"sql_wrong_key\"]",
                    "controls = [\"sql_key\"]",
                )
            },
            error: "unpaired controls",
        },
        Mutation {
            name: "control_empty",
            apply: |c| {
                edit(
                    c,
                    SCENARIOS,
                    "controls = [\"loop_rebound\"]",
                    "controls = []",
                )
            },
            error: "controls must not be empty",
        },
        Mutation {
            name: "scenario_schema_version",
            apply: |c| edit(c, SCENARIOS, "schema_version = 1", "schema_version = 2"),
            error: "schema_version",
        },
        Mutation {
            name: "scenario_unknown_field",
            apply: |c| {
                edit_row(c, SCENARIOS, "alias", |r| {
                    r.replace("evidence = \"proof\"", "evidence = \"proof\"\nweight = 1")
                })
            },
            error: "scenario alias: keys",
        },
        Mutation {
            name: "scenario_empty_text",
            apply: |c| set_field(c, SCENARIOS, "alias", "feature", "\"\""),
            error: "feature must not be empty",
        },
        // Binding structure.
        Mutation {
            name: "binding_duplicate",
            apply: |c| {
                let row = block(&text(c, "go/bindings.toml"), "rebound");
                append_row(c, "go/bindings.toml", &row);
            },
            error: "duplicate scenario id",
        },
        Mutation {
            name: "binding_skipped",
            apply: |c| remove_row(c, "ruby/bindings.toml", "distinct_join"),
            error: "ruby/bindings.toml: missing case distinct_join",
        },
        Mutation {
            name: "binding_foreign",
            apply: |c| {
                edit_row(c, "php/bindings.toml", "alias", |r| {
                    r.replace("id = \"alias\"", "id = \"alias_extra\"")
                })
            },
            error: "case alias_extra: foreign scenario id",
        },
        Mutation {
            name: "binding_expected_override",
            apply: |c| {
                edit(
                    c,
                    "java/bindings.toml",
                    "id = \"one_arm\"\n",
                    "id = \"one_arm\"\nexpected = \"EstablishedUnderModel\"\n",
                )
            },
            error: "expected outcome override",
        },
        Mutation {
            name: "binding_unknown_field",
            apply: |c| {
                edit(
                    c,
                    "java/bindings.toml",
                    "id = \"one_arm\"\n",
                    "id = \"one_arm\"\nnote = \"x\"\n",
                )
            },
            error: "unknown field \"note\"",
        },
        Mutation {
            name: "binding_wrong_grammar",
            apply: |c| {
                edit(
                    c,
                    "typescript/bindings.toml",
                    "grammar = \"typescript\"",
                    "grammar = \"javascript\"",
                )
            },
            error: "wrong grammar",
        },
        Mutation {
            name: "binding_wrong_source",
            apply: |c| {
                set_field(
                    c,
                    "javascript/bindings.toml",
                    "alias",
                    "source",
                    "\"cases.mjs\"",
                )
            },
            error: "source \"cases.mjs\"",
        },
        Mutation {
            name: "binding_wrong_policy",
            apply: |c| {
                set_field(
                    c,
                    "javascript/bindings.toml",
                    "sql_key",
                    "policy",
                    "\"docflow.publish\"",
                )
            },
            error: "policy \"docflow.publish\"",
        },
        Mutation {
            name: "binding_extra_loader_symbol",
            apply: |c| {
                edit(
                    c,
                    "javascript/bindings.toml",
                    "id = \"straight\"\n",
                    "id = \"straight\"\nloader_symbol = \"./store.js#db.loadDocument\"\n",
                )
            },
            error: "loader_symbol belongs",
        },
        Mutation {
            name: "binding_dropped_guard_origin",
            apply: |c| {
                edit_row(c, "python/bindings.toml", "straight", |r| {
                    let at = r.find("guard_origin = ").unwrap_or(r.len());
                    let end = r[at..].find('\n').map_or(r.len(), |e| at + e + 1);
                    format!("{}{}", &r[..at], &r[end..])
                });
            },
            error: "guard_origin is absent exactly",
        },
        Mutation {
            name: "binding_guard_call_absent",
            apply: |c| {
                set_field(
                    c,
                    "python/bindings.toml",
                    "alias",
                    "guard_call",
                    "\"require_editor\"",
                )
            },
            error: "guard_call \"require_editor\" is not in the source",
        },
        Mutation {
            name: "binding_owner_differs",
            apply: |c| {
                edit(
                    c,
                    "python/bindings.toml",
                    "id = \"straight\"\n",
                    "id = \"straight\"\nowner = \"docflow\"\n",
                )
            },
            error: "owner differs",
        },
        Mutation {
            name: "binding_entry_misspelled",
            apply: |c| set_field(c, "go/bindings.toml", "one_arm", "entry", "\"Onearm\""),
            error: "spelled 0 times",
        },
        // Coordinates.
        Mutation {
            name: "column_shifted",
            apply: |c| {
                let col: usize = get_field(c, "python/bindings.toml", "straight", "column")
                    .parse()
                    .unwrap_or(0);
                set_field(
                    c,
                    "python/bindings.toml",
                    "straight",
                    "column",
                    &(col + 1).to_string(),
                );
            },
            error: "crossed coordinates",
        },
        Mutation {
            name: "name_at_call_start",
            apply: |c| {
                let cc = get_field(c, "go/bindings.toml", "straight", "call_column");
                set_field(c, "go/bindings.toml", "straight", "column", &cc);
            },
            error: "crossed coordinates",
        },
        Mutation {
            name: "call_start_shifted",
            apply: |c| {
                let col: usize = get_field(c, "go/bindings.toml", "straight", "column")
                    .parse()
                    .unwrap_or(0);
                let cc: usize = get_field(c, "go/bindings.toml", "straight", "call_column")
                    .parse()
                    .unwrap_or(0);
                set_field(
                    c,
                    "go/bindings.toml",
                    "straight",
                    "column",
                    &(col + 1).to_string(),
                );
                set_field(
                    c,
                    "go/bindings.toml",
                    "straight",
                    "call_column",
                    &(cc + 1).to_string(),
                );
            },
            error: "is not at",
        },
        Mutation {
            name: "lines_crossed",
            apply: |c| {
                let p = "csharp/bindings.toml";
                let a = get_field(c, p, "straight", "line");
                let b = get_field(c, p, "wrong_resource", "line");
                set_field(c, p, "straight", "line", &b);
                set_field(c, p, "wrong_resource", "line", &a);
            },
            error: "is outside entry",
        },
        Mutation {
            name: "line_out_of_range",
            apply: |c| set_field(c, "java/bindings.toml", "straight", "line", "100000"),
            error: "line 100000 is out of range",
        },
        Mutation {
            name: "column_out_of_range",
            apply: |c| {
                set_field(c, "java/bindings.toml", "straight", "column", "500");
                set_field(c, "java/bindings.toml", "straight", "call_column", "500");
            },
            error: "is out of range on line",
        },
        Mutation {
            name: "position_zero",
            apply: |c| set_field(c, "php/bindings.toml", "straight", "column", "0"),
            error: "column 0 is not a one-based position",
        },
        Mutation {
            name: "position_negative",
            apply: |c| set_field(c, "php/bindings.toml", "straight", "line", "-1"),
            error: "line -1 is not a one-based position",
        },
        Mutation {
            name: "position_string",
            apply: |c| set_field(c, "php/bindings.toml", "straight", "line", "\"8\""),
            error: "line must be an integer",
        },
        Mutation {
            name: "multibyte_non_boundary",
            apply: |c| {
                multibyte_prefix(c);
                set_field(c, "typescript/bindings.toml", "straight", "column", "7");
                set_field(
                    c,
                    "typescript/bindings.toml",
                    "straight",
                    "call_column",
                    "7",
                );
            },
            error: "byte offset 7 on line 11 is not a character boundary",
        },
        Mutation {
            name: "multibyte_stale_columns",
            apply: multibyte_prefix,
            error: "typescript/bindings.toml: case straight: site \"publish(\" is not at",
        },
        Mutation {
            name: "terminal_spelling",
            apply: |c| set_field(c, "csharp/bindings.toml", "straight", "sink", "\"publish\""),
            error: "does not end with the sink",
        },
        Mutation {
            name: "terminal_symbol_mismatch",
            apply: |c| {
                set_field(c, "csharp/bindings.toml", "straight", "sink", "\"publish\"");
                set_field(
                    c,
                    "csharp/bindings.toml",
                    "straight",
                    "site",
                    "\"publish(\"",
                );
            },
            error: "is not at",
        },
        Mutation {
            name: "terminal_not_a_sink",
            apply: |c| {
                set_field(
                    c,
                    "python/bindings.toml",
                    "straight",
                    "sink",
                    "\"require_publisher\"",
                )
            },
            error: "is not the publish terminal",
        },
        Mutation {
            name: "second_terminal",
            apply: |c| {
                edit(
                    c,
                    "python/cases.py",
                    "    require_publisher(user, doc)\n    publish(doc)\n",
                    "    require_publisher(user, doc)\n    publish(doc); publish(doc)\n",
                );
            },
            error: "site \"publish(\" occurs 16 times in the source but 15 are bound",
        },
        Mutation {
            name: "entry_renamed_in_source",
            apply: |c| edit(c, "csharp/cases.cs", "OneArm(", "OneArmRenamed("),
            error: "entry \"OneArm\" is spelled 0 times",
        },
        Mutation {
            name: "guard_prefix_lookalike",
            apply: |c| {
                edit(
                    c,
                    "typescript/cases.ts",
                    "  requirePublisher(user, doc);\n  publish(doc);\n",
                    "  xrequirePublisher(user, doc);\n  publish(doc);\n",
                );
            },
            error: "case straight: no call of guard_call \"requirePublisher\"",
        },
        Mutation {
            name: "guard_suffix_lookalike",
            apply: |c| {
                edit(
                    c,
                    "typescript/cases.ts",
                    "  requirePublisher(user, doc);\n  publish(doc);\n",
                    "  requirePublishers(user, doc);\n  publish(doc);\n",
                );
            },
            error: "case straight: no call of guard_call \"requirePublisher\"",
        },
        Mutation {
            name: "guard_only_after_sink",
            apply: |c| {
                edit(
                    c,
                    "typescript/cases.ts",
                    "  requirePublisher(user, doc);\n  publish(doc);\n",
                    "  void 0;\n  publish(doc); requirePublisher(user, doc);\n",
                );
            },
            error: "case straight: no call of guard_call \"requirePublisher\"",
        },
        // Corpus layout.
        Mutation {
            name: "source_swap",
            apply: |c| {
                let py = c.get("python/cases.py").cloned().unwrap_or_default();
                let go = c.get("go/cases.go").cloned().unwrap_or_default();
                c.insert("python/cases.py".into(), go);
                c.insert("go/cases.go".into(), py);
            },
            error: "go/bindings.toml: case",
        },
        Mutation {
            name: "source_not_utf8",
            apply: |c| {
                let src = c
                    .get_mut("ruby/cases.rb")
                    .unwrap_or_else(|| panic!("no ruby source"));
                let at = src.iter().position(|&b| b == b'#').unwrap_or(0);
                src.insert(at + 1, 0xFF);
            },
            error: "cases.rb is not UTF-8",
        },
        Mutation {
            name: "foreign_directory",
            apply: |c| {
                let go = c.get("go/bindings.toml").cloned().unwrap_or_default();
                c.insert("scala/bindings.toml".into(), go);
            },
            error: "foreign path \"scala/bindings.toml\"",
        },
        Mutation {
            name: "foreign_file",
            apply: |c| {
                c.insert("python/extra.py".into(), b"pass\n".to_vec());
            },
            error: "foreign path \"python/extra.py\"",
        },
        Mutation {
            name: "missing_source",
            apply: |c| {
                c.remove("tsx/cases.tsx");
            },
            error: "missing path \"tsx/cases.tsx\"",
        },
    ]
}
