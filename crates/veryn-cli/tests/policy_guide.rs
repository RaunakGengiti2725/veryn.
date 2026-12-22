use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
    process::{self, Command},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_verify::policy::{Dialect, GuardKind, StatementKind, Trigger};

const DOC: &str = include_str!("../../../docs/policy.md");
const PARSER: &str = include_str!("../../veryn-verify/src/policy/parse.rs");
const POLICY: &str = include_str!("../../../fixtures/ts/f01_login_vs_admin/policy.toml");
const SOURCE: &str = include_str!("../../../fixtures/ts/f01_login_vs_admin/src/workspace.ts");

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self::at(stamp)
    }

    fn at(stamp: u128) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("policy-guide-{}-{stamp}-{id}", process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(dir.join("src/workspace.ts"), SOURCE).unwrap();
        Self(dir)
    }

    fn analyze(&self, policy: &str) -> Result<(), String> {
        self.report(policy).map(|_| ())
    }

    fn version(&self, policy: &str) -> String {
        let bytes = self.report(policy).unwrap();
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        report["inputs"]["policy_version"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn report(&self, policy: &str) -> Result<Vec<u8>, String> {
        fs::write(self.0.join("policy.toml"), policy).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("analyze")
            .arg(&self.0)
            .args(["--format", "json"])
            .output()
            .unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        if out.status.success() {
            assert!(stderr.is_empty() && !out.stdout.is_empty());
            Ok(out.stdout)
        } else {
            assert_eq!(out.status.code(), Some(1), "{stderr}");
            assert!(out.stdout.is_empty() && stderr.starts_with("veryn: "));
            Err(stderr)
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

type Table<'a> = BTreeMap<&'a str, (&'a str, &'a str)>;

fn table<'a>(doc: &'a str, heading: &str) -> Option<Table<'a>> {
    let title = format!("## {heading}");
    let rows = doc
        .lines()
        .skip_while(|s| *s != title)
        .skip(1)
        .take_while(|s| !s.starts_with("## "))
        .enumerate()
        .filter(|(_, s)| s.starts_with('|'))
        .collect::<Vec<_>>();
    if rows.windows(2).any(|w| w[0].0 + 1 != w[1].0) {
        return None;
    }
    let mut lines = rows.into_iter().map(|(_, line)| line);
    if lines.next()? != "| Key | Presence | Value |" || lines.next()? != "| --- | --- | --- |" {
        return None;
    }
    let mut keys = Table::new();
    for line in lines {
        let [key, presence, value]: [&str; 3] = line
            .strip_prefix('|')?
            .strip_suffix('|')?
            .split('|')
            .map(str::trim)
            .collect::<Vec<_>>()
            .try_into()
            .ok()?;
        let key = key.strip_prefix('`')?.strip_suffix('`')?;
        if value.is_empty()
            || !matches!(presence, "required" | "optional" | "one of")
            || keys.insert(key, (presence, value)).is_some()
        {
            return None;
        }
    }
    Some(keys)
}

// Read each allowlist in its own parser function, including nested tables.
fn keys(start: &str, marker: &str) -> BTreeSet<&'static str> {
    let body = PARSER
        .split_once(start)
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let list = body
        .split_once(marker)
        .unwrap_or_else(|| panic!("missing {marker} in {start}"))
        .1
        .split_once(']')
        .unwrap()
        .0;
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.strip_prefix('"').unwrap().strip_suffix('"').unwrap())
        .collect()
}

fn parser_keys(heading: &str) -> BTreeSet<String> {
    let top = match heading {
        "Top level" => keys("const ROOT_KEYS:", "= &["),
        "Imported callee" => keys("fn callee(", "callee.only(&["),
        "Language callee" => keys("fn project_document(", "c.only(&["),
        "sink: explicit" | "sink: SQL" => {
            let mut all = keys("fn sink<", "entry.only(&[");
            if heading == "sink: explicit" {
                all = &all - &keys("fn sink<", "if [");
            } else {
                all.remove("action");
                all.remove("resource");
            }
            all
        }
        "guard" => keys("fn guard<", "entry.only(&["),
        "implies" => keys("fn implication(", "entry.only(&["),
        other => keys(&format!("fn {other}("), "entry.only(&["),
    };
    let mut result: BTreeSet<_> = top.into_iter().map(str::to_owned).collect();
    for (section, prefix, function, marker) in [
        ("entrypoint", "match", "fn entrypoint(", "target.only(&["),
        ("guard", "establishes", "fn guard<", "establishes.only(&["),
        ("loader", "returns_row", "fn loader(", "row.only(&["),
        ("sink: SQL", "tables.T", "fn sink<", "table.only(&["),
        (
            "sink: SQL",
            "tables.T.reference",
            "fn sink_reference(",
            "reference.only(&[",
        ),
        (
            "sink: SQL",
            "tables.T.owner",
            "fn sink_owner(",
            "owner.only(&[",
        ),
    ] {
        if section == heading {
            result.extend(
                keys(function, marker)
                    .iter()
                    .map(|key| format!("{prefix}.{key}")),
            );
        }
    }
    result
}

fn blocks<'a>(doc: &'a str, lang: &str) -> Vec<&'a str> {
    doc.split(&format!("```{lang}\n"))
        .skip(1)
        .map(|rest| rest.split_once("\n```").unwrap().0)
        .collect()
}

// Only the fixture is complete. Every other example needs just the version:
// the implication and predicate use built-ins, so neither needs a guard.
fn complete(block: &str) -> String {
    if block.starts_with("[[") {
        format!("schema_version = 0\n{block}")
    } else {
        block.to_owned()
    }
}

const SECTIONS: [&str; 10] = [
    "Complete example",
    "Language callee",
    "entrypoint",
    "guard",
    "implies",
    "predicate",
    "loader",
    "non_guard",
    "sink: explicit",
    "sink: SQL",
];

fn example<'a>(doc: &'a str, section: &str) -> &'a str {
    let body = doc
        .split_once(&format!("## {section}\n"))
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let examples = blocks(body, "toml");
    assert_eq!(examples.len(), 1);
    examples[0]
}

fn errors_match(project: &Project, doc: &str) -> bool {
    let errors = blocks(doc, "text");
    let inputs = [
        "schema_version = 1",
        "schema_version = 0\n[[guard]]\nkind = \"throws\"",
    ];
    errors.len() == inputs.len()
        && inputs
            .into_iter()
            .zip(errors)
            .all(|(input, error)| project.analyze(input) == Err(format!("{error}\n")))
}

#[test]
fn examples_and_diagnostics_match_the_cli() {
    let project = Project::new();
    let doc = DOC.replace("\r\n", "\n");
    assert_eq!(blocks(&doc, "toml").len(), SECTIONS.len());
    assert_eq!(
        example(&doc, SECTIONS[0]),
        POLICY.replace("\r\n", "\n").trim_end()
    );
    assert_eq!(
        blocks(&doc, "ts"),
        [SOURCE.replace("\r\n", "\n").trim_end()]
    );
    for section in SECTIONS {
        project.analyze(&complete(example(&doc, section))).unwrap();
    }
    assert!(errors_match(&project, &doc));
}

fn check_presence(project: &Project, section: &str, rows: &Table<'_>, block: &str) {
    let callee = matches!(section, "Imported callee" | "Language callee");
    for (&key, &(presence, _)) in rows {
        let path = if callee {
            format!("callee.{key}")
        } else if key.starts_with("tables.T.owner") {
            // A table cannot have both, so the example declares `owner` on another one.
            key.replace(".T.", ".notes.")
        } else {
            key.replace(".T.", ".labels.")
        };
        // Exercise each alternative on its own, without an incompatible sibling.
        let alternative = match key {
            "match.export" => Some(
                "[[entrypoint]]\nmatch.file = \"src/workspace.ts\"\nmatch.export = \"updateWorkspace\"\nprincipal = \"param:0\"",
            ),
            "params_from_arg" => Some(
                "[[sink]]\ncallee = { import = \"./db\", name = \"query\" }\nsql_arg = 0\nparams_from_arg = 1\ndialect = \"postgres\"\ntables.labels.key = \"id\"\ntables.labels.action_for = { SELECT = \"read\" }",
            ),
            _ => None,
        };
        let input = alternative.unwrap_or(block);
        if alternative.is_some() {
            project.analyze(&complete(input)).unwrap();
        }
        let stripped = input
            .lines()
            .filter(|line| {
                let lhs = line.split_once(" = ").map_or(*line, |(lhs, _)| lhs);
                lhs != path && !lhs.strip_prefix(&path).is_some_and(|s| s.starts_with('.'))
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(input, stripped, "{section}.{key} was not exercised");
        let result = project.analyze(&complete(&stripped));
        let observed = if result.is_ok() {
            "optional"
        } else if matches!(
            key,
            "match.export" | "match.symbol" | "params_arg" | "params_from_arg"
        ) {
            "one of"
        } else {
            "required"
        };
        assert_eq!(presence, observed, "{section}.{key}: {result:?}");
    }
}

#[test]
fn every_key_matches_the_parser_and_its_presence_matches_the_cli() {
    let project = Project::new();
    let doc = DOC.replace("\r\n", "\n");
    for section in ["Top level", "Imported callee"]
        .into_iter()
        .chain(SECTIONS[1..].iter().copied())
    {
        let rows = table(&doc, section).unwrap();
        assert_eq!(
            rows.keys().copied().collect::<Vec<_>>(),
            parser_keys(section)
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "{section}"
        );
        if section == "Top level" {
            let all = rows
                .keys()
                .map(|key| {
                    if *key == "schema_version" {
                        "schema_version = 0".to_owned()
                    } else {
                        format!("{key} = []")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            project.analyze(&all).unwrap();
            check_presence(&project, section, &rows, &all);
        } else {
            let owner = if section == "Imported callee" {
                "sink: SQL"
            } else {
                section
            };
            check_presence(&project, section, &rows, example(&doc, owner));
        }
    }
}

#[test]
fn controls_reject_drift_with_both_line_endings() {
    let project = Project::new();
    let lf = DOC.replace("\r\n", "\n");
    let expected = table(&lf, "guard").unwrap();
    for doc in [&lf, &lf.replace('\n', "\r\n")] {
        assert_eq!(table(doc, "guard").unwrap(), expected);
        for changed in [
            doc.replace("| `kind` |", "| `kinds` |"),
            doc.replace("| required |", "| swap |")
                .replace("| optional |", "| required |")
                .replace("| swap |", "| optional |"),
            doc.split_inclusive('\n')
                .filter(|line| !line.starts_with("| `kind` |"))
                .collect(),
            doc.replace("| `kind` |", "| `kind` | extra |"),
        ] {
            assert_ne!(table(&changed, "guard").as_ref(), Some(&expected));
        }
        let broken = doc
            .replace("kind = \"async_throws\"", "kind = \"unsupported\"")
            .replace("\r\n", "\n");
        assert!(
            project
                .analyze(&complete(example(&broken, "guard")))
                .is_err()
        );
        let changed = doc.replace("guard[0]", "guard[1]").replace("\r\n", "\n");
        assert!(!errors_match(&project, &changed));
    }
}

#[test]
fn simultaneous_projects_do_not_share_a_directory() {
    let first = Project::at(100);
    let second = Project::at(100);
    assert_ne!(first.0, second.0);
}

fn assert_claim(doc: &str, claim: &str, false_claim: &str) {
    let check = |text: &str| text.replace("\r\n", "\n").contains(claim);
    assert!(check(doc), "missing: {claim}");
    let changed = doc.replace(claim, false_claim);
    for ending in ["\n", "\r\n"] {
        assert!(!check(&changed.replace('\n', ending)), "{false_claim}");
    }
}

#[test]
fn policy_versions_confirm_defaults() {
    let project = Project::new();
    let doc = DOC.replace("\r\n", "\n");
    let defaults = Trigger::default_set()
        .into_iter()
        .map(|trigger| trigger.to_string())
        .collect::<Vec<_>>();
    assert_eq!(defaults, ["alias_mutation", "field_write"]);
    let with = |items: &str| {
        project.version(&format!(
            "{POLICY}\n[[predicate]]\nname = \"Authenticated\"\ninvalidated_by = {items}"
        ))
    };
    let base = project.version(POLICY);
    assert_eq!(base, with(&serde_json::to_string(&defaults).unwrap()));
    assert_ne!(base, with("[\"await\"]"));
    assert_ne!(base, with("[]"));
    assert_claim(
        &doc,
        "Without an entry, `alias_mutation` and `field_write` invalidate the fact.",
        "There are no defaults.",
    );
    assert_claim(
        &doc,
        "`invalidated_by` replaces that default list.",
        "`invalidated_by` extends that list.",
    );
    assert_claim(
        &doc,
        "Omitting either default trigger\nweakens the check.",
        "Omitting either trigger strengthens the check.",
    );
    assert_claim(
        &doc,
        "With `[]`, no trigger invalidates the fact.",
        "With `[]`, the defaults apply.",
    );
    assert!(
        example(&doc, "predicate")
            .contains("invalidated_by = [\"alias_mutation\", \"field_write\", \"await\"]")
    );

    let rule = format!("{POLICY}\n{}", example(&doc, "non_guard"));
    let omitted = project.version(&rule.replace("pure = false", ""));
    assert_eq!(omitted, project.version(&rule));
    assert_ne!(
        omitted,
        project.version(&rule.replace("pure = false", "pure = true"))
    );
    assert_eq!(
        table(&doc, "non_guard").unwrap()["pure"].1,
        "Boolean, default `false`."
    );
    assert_claim(
        &doc,
        "Boolean, default `false`.",
        "Boolean, default `true`.",
    );
    assert_claim(
        &doc,
        "`pure = false` means the call may change the guarded value.",
        "`pure = false` rules out changes.",
    );
}

fn vocabulary(doc: &str, section: &str, key: &str) -> Vec<String> {
    table(doc, section).unwrap()[key]
        .1
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn check_list(doc: &str, section: &str, key: &str, expected: Vec<String>, invented: &str) {
    let matches = |text: &str| {
        let mut actual = vocabulary(text, section, key);
        actual.sort();
        actual == expected
    };
    assert!(matches(doc), "{section}.{key}: {expected:?}");
    let value = table(doc, section).unwrap()[key].1;
    let token = format!("`{}`", expected[0]);
    for change in [String::new(), format!("{token}, `{invented}`")] {
        let changed = doc.replace(value, &value.replace(&token, &change));
        assert!(!matches(&changed));
        assert!(!matches(&changed.replace('\n', "\r\n")));
    }
}

fn names(items: &[impl ToString]) -> Vec<String> {
    let mut values: Vec<_> = items.iter().map(ToString::to_string).collect();
    values.sort();
    values
}

#[test]
fn value_columns_match_closed_vocabularies() {
    let doc = DOC.replace("\r\n", "\n");
    check_list(&doc, "guard", "kind", names(GuardKind::ALL), "returns_row");
    check_list(&doc, "sink: SQL", "dialect", names(Dialect::ALL), "oracle");
    check_list(
        &doc,
        "sink: SQL",
        "tables.T.action_for",
        names(StatementKind::ALL),
        "MERGE",
    );
    let triggers = [
        Trigger::AliasMutation,
        Trigger::Await,
        Trigger::FieldWrite(None),
        Trigger::FieldWrite(Some("field".into())),
    ];
    // Trigger has no ALL constant. Include the parser's field prefix as a
    // concrete example alongside its literal spellings.
    let mut spellings: Vec<_> = PARSER
        .split_once("fn parse_trigger(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0
        .split('"')
        .skip(1)
        .step_by(2)
        .map(|s| {
            if s.ends_with(':') {
                format!("{s}field")
            } else {
                s.to_owned()
            }
        })
        .collect();
    spellings.sort();
    assert_eq!(names(&triggers), spellings);
    check_list(
        &doc,
        "predicate",
        "invalidated_by",
        names(&triggers),
        "yield",
    );
    let project = Project::new();
    let predicate = example(&doc, "predicate");
    for name in names(&triggers).into_iter().chain(["yield".into()]) {
        let input = predicate.replace(
            "[\"alias_mutation\", \"field_write\", \"await\"]",
            &format!("[\"{name}\"]"),
        );
        assert_eq!(
            project.analyze(&complete(&input)).is_ok(),
            name != "yield",
            "{name}"
        );
    }
    let sql = example(&doc, "sink: SQL").replace(
        "SELECT = \"read\", INSERT = \"create\"",
        "SELECT = \"read\", INSERT = \"create\", UPDATE = \"update\", DELETE = \"delete\"",
    );
    let allowed = StatementKind::ALL
        .iter()
        .filter_map(|kind| {
            let list = format!("[\"{kind}\"]");
            project
                .analyze(&complete(&sql.replace("[\"SELECT\"]", &list)))
                .ok()
                .map(|()| list)
        })
        .collect();
    check_list(
        &doc,
        "sink: SQL",
        "tables.T.reference.kinds",
        allowed,
        "[\"UPDATE\"]",
    );
    project.analyze("schema_version = 0").unwrap();
    assert!(project.analyze("schema_version = 1").is_err());
    assert_eq!(vocabulary(&doc, "Top level", "schema_version"), ["0"]);
    assert_claim(&doc, "Integer `0`.", "Integer `1`.");
}

#[test]
fn documented_restrictions_have_cli_counterexamples() {
    let doc = DOC.replace("\r\n", "\n");
    let project = Project::new();
    let entry = example(&doc, "entrypoint");
    let export = entry.replace("match.symbol", "match.export");
    let guard = example(&doc, "guard");
    let sql = example(&doc, "sink: SQL").replace("params_arg =", "params_from_arg =");
    let equal = "[[implies]]\nfrom = \"Equal(a, b)\"\nto = \"Authenticated(a)\"";
    let max = entry.replace("disambiguator = 0", "disambiguator = 4294967295");
    let loader = example(&doc, "loader");
    let reject = |claim, incorrect, valid: &str, invalid: String| {
        project.analyze(&complete(valid)).unwrap();
        let error = project.analyze(&complete(&invalid)).unwrap_err();
        assert_eq!(error.lines().count(), 1);
        assert_claim(&doc, claim, incorrect);
    };
    reject(
        "Choose exactly one of `export` and `symbol`",
        "Use both",
        entry,
        format!(
            "{}\nmatch.export = \"updateWorkspace\"",
            entry.replace("match.disambiguator = 0", "")
        ),
    );
    reject("only with `symbol`", "only with `export`", entry, export);
    reject(
        "Use one rule per callee",
        "Use several rules per callee",
        guard,
        format!(
            "{guard}\n[[non_guard]]\ncallee = {{ import = \"./auth\", name = \"requireLogin\" }}"
        ),
    );
    reject(
        "Implications cannot form cycles",
        "Implications can form cycles",
        equal,
        equal.replace("Authenticated(a)", "Equal(b, a)"),
    );
    reject(
        "two\n(`Equal`,",
        "four\n(`Equal`,",
        equal,
        equal.replace("Equal(a, b)", "Equal(a, b, c, d)"),
    );
    reject(
        "through 4294967295",
        "through 65535",
        &max,
        max.replace("4294967295", "4294967296"),
    );
    reject(
        "without leading zeros",
        "with leading zeros",
        entry,
        entry.replace("param:0", "param:00"),
    );
    reject(
        "Imported callee. |\n| `returns_row`",
        "Imported or language callee. |\n| `returns_row`",
        loader,
        loader.replace("import = \"./store\"", "lang = \"python\""),
    );
    reject(
        "one policy error at a time",
        "all policy errors together",
        guard,
        "[[guard]]\nkind = \"other\"\n[[loader]]".into(),
    );
    reject(
        "Only `returns_checked` takes `ret`",
        "Every kind takes `ret`",
        guard,
        guard.replace("arg:0", "ret"),
    );
    reject(
        "only with `params_arg`",
        "with both forms",
        &sql.replace("arity = 2", ""),
        sql,
    );
    let returns_checked = guard.replace("async_throws", "returns_checked");
    reject(
        "takes `ret` and it requires it",
        "takes `ret`, which is optional",
        &returns_checked.replace("arg:0", "ret"),
        returns_checked,
    );
    reject(
        "A field name also allows `$` anywhere",
        "A field name never allows `$`",
        &entry.replace("param:0", "param:0.$id"),
        entry.replace("param:0", "param:0.bad-field"),
    );
    reject(
        "`[]` means no context",
        "`[]` is refused",
        entry,
        entry.replace("context = []", "context = [\"\"]"),
    );
    let sql_from = example(&doc, "sink: SQL")
        .replace("params_arg =", "params_from_arg =")
        .replace("arity = 2\n", "");
    reject(
        "Must exceed `sql_arg`",
        "Must be below `sql_arg`",
        &sql_from,
        sql_from.replace("sql_arg = 0", "sql_arg = 1"),
    );
    let sql_example = example(&doc, "sink: SQL");
    reject(
        "Requires an `INSERT` action",
        "Requires an `UPDATE` action",
        sql_example,
        sql_example.replace(
            "SELECT = \"read\", INSERT = \"create\"",
            "SELECT = \"read\", UPDATE = \"update\"",
        ),
    );
    reject(
        "Requires a `SELECT` action",
        "Requires a `DELETE` action",
        sql_example,
        sql_example.replace(
            "SELECT = \"read\", INSERT = \"create\"",
            "INSERT = \"create\", DELETE = \"delete\"",
        ),
    );
    let owned = "tables.notes.action_for = { SELECT = \"read\", UPDATE = \"update\" }";
    assert!(sql_example.contains(owned));
    reject(
        "Cannot be combined with `reference`",
        "Can be combined with `reference`",
        sql_example,
        format!(
            "{sql_example}\ntables.notes.reference.kinds = [\"SELECT\"]\ntables.notes.reference.reason = \"Shared.\""
        ),
    );
    reject(
        "No other statement kind may have that action",
        "Other statement kinds may have that action",
        sql_example,
        sql_example.replace(owned, &owned.replace("\"update\"", "\"read\"")),
    );
    reject(
        "The action of `SELECT`, in an array",
        "Any action, in an array",
        sql_example,
        sql_example.replace("owner.actions = [\"read\"]", "owner.actions = [\"update\"]"),
    );
    reject(
        "The `key` column of the table",
        "Any column of the table",
        sql_example,
        sql_example.replace("owner.column = \"user_id\"", "owner.column = \"id\""),
    );
    reject(
        "starting with `principal`",
        "independent of `principal`",
        entry,
        entry.replace("param:0.id", "param:1.id"),
    );
    reject(
        "with one to four fields",
        "with any number of fields",
        &entry.replace("param:0.id", "param:0.a.b.c.d"),
        entry.replace("param:0.id", "param:0.a.b.c.d.e"),
    );
    let allowed_const = "[[implies]]\nfrom = \"MemberOf(u, r)\"\nto = \"Allowed(u, 'read', r)\"";
    reject(
        "Only the second argument of `Allowed`",
        "Only the first argument of `Allowed`",
        allowed_const,
        allowed_const.replace("Allowed(u, 'read', r)", "Allowed('read', u, r)"),
    );
    reject(
        "veryn rejects unknown keys",
        "veryn ignores unknown keys",
        entry,
        format!("{entry}\nunknown_key = 1"),
    );

    let pred_example = example(&doc, "predicate");
    let defaults = Trigger::default_set()
        .into_iter()
        .map(|t| t.to_string())
        .collect::<Vec<_>>();
    assert!(
        defaults
            .iter()
            .all(|d| pred_example.contains(&format!("\"{d}\"")))
            && pred_example.contains("\"await\"")
    );
    assert_claim(
        &doc,
        "keeps both defaults and adds `await`",
        "drops both defaults and adds `await`",
    );

    // These three statements describe analyzer semantics that no policy file
    // syntax error can demonstrate, so the guide text itself is pinned.
    assert_claim(
        &doc,
        "only if the call does not mutate",
        "even if the call does mutate",
    );
    assert_claim(
        &doc,
        "veryn does not check that a\nguard does what you say it does.",
        "veryn checks that a\nguard does what you say it does.",
    );
    assert_claim(
        &doc,
        "`Unknown` never counts as a pass.",
        "`Unknown` counts as a pass.",
    );
}
