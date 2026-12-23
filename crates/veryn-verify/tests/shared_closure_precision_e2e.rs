//! Closure creation and escape through the shared lowering route.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::Outcome;
use veryn_core::{
    evidence::UnknownCause::{
        DynamicCall, MayMutation, OpaqueCall, UnboundResource, UnsupportedConstruct,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Tsx, Typescript};

struct Case {
    g: Grammar,
    source: String,
    policy: String,
    // None denotes a located gap.
    want: Option<TaskState>,
}

impl Case {
    fn new(g: Grammar, body: &str, want: Option<TaskState>) -> Self {
        let mut policy = fixtures::policy(g);
        if body.contains("publish(doc.owner)") {
            policy = policy.replace("arg:1", "arg:1.owner")
                + "[[predicate]]\nname = \"Publisher\"\ninvalidated_by = [\"field_write\", \"alias_mutation\"]\n";
        }
        let prefix = if body.contains("await ") {
            policy = policy.replace("kind = \"throws\"", "kind = \"async_throws\"");
            "async "
        } else {
            ""
        };
        let extra = if body.contains("other") {
            ", other"
        } else {
            ""
        };
        let source = if g == Python {
            format!(
                "from docflow.auth import require_publisher\nfrom docflow.store import publish\n{prefix}def run(user, doc, x, k{extra}):\n    {}\n",
                body.replace('\n', "\n    ")
            )
        } else {
            format!(
                "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport {prefix}function run(user, doc, x, k{extra}) {{\n  {body}\n}}\n"
            )
        };
        Self {
            g,
            source,
            policy,
            want,
        }
    }

    /// A right program. It loads its row, since an object of the caller has no proof.
    fn proved(g: Grammar, body: &str) -> Self {
        let mut case = Self::new(g, body, Some(PROVED));
        case.source = fixtures::loaded(g, &case.source);
        case
    }

    fn check(&self) -> String {
        let run = adapter::run(self.g, fixtures::path(self.g), &self.source, &self.policy);
        let at = format!("{:?} {}", self.g, self.source);
        match run.outcomes.as_slice() {
            [Outcome::Checked { site, task, .. }] => {
                assert_eq!(site.function().qualified_symbol(), "run", "{at}");
                assert_eq!(Some(&task.state), self.want.as_ref(), "{at}");
            }
            [Outcome::Gap { site, causes }] => {
                assert_eq!(site.function().qualified_symbol(), "run", "{at}");
                assert_eq!(site.callee_hint(), "publish", "{at}");
                assert_eq!(causes, &[UnsupportedConstruct].into(), "{at}");
                assert_eq!(self.want, None, "{at}");
            }
            other => panic!("{at}: {other:?}"),
        }
        format!("{:?}", run.outcomes)
    }
}

// The parameter `x` is called with a closure, so `x` may hold it and may be the same
// object as `doc`. The later sink is given a part of `doc` and may run that closure.
fn escapes() -> Vec<Case> {
    let mut cases = vec![];
    for g in [Typescript, Tsx] {
        for (shape, in_loop) in [
            ("for (const i of k) { const f = () => doc; x(f); }", true),
            ("for (const i of k) { x(() => doc); }", true),
            ("const f = () => doc; for (const i of k) { x(f); }", true),
            ("const f = () => doc; x(f);", false),
            ("x(() => doc);", false),
            ("const f = function* () { yield doc; }; x(f);", false),
            ("const f = async function* () { yield doc; }; x(f);", false),
            ("const o = { m() { return doc; } }; x(o);", false),
        ] {
            let prefix = if shape.contains("async ") {
                "await "
            } else {
                ""
            };
            let causes = if in_loop {
                vec![DynamicCall, OpaqueCall, UnsupportedConstruct]
            } else {
                vec![DynamicCall, OpaqueCall]
            };
            cases.push(Case::new(
                g,
                &format!(
                    "doc.owner; {prefix}requirePublisher(user, doc); {shape} publish(doc.owner);"
                ),
                Some(TaskState::Unknown(causes)),
            ));
        }
    }
    for body in [
        "doc.owner\ntry:\n    require_publisher(user, doc)\n    f = lambda: doc\n    x(f)\nexcept Exception:\n    return\npublish(doc.owner)",
        "doc.owner\nrequire_publisher(user, doc)\nf = lambda: doc\nx(f)\npublish(doc.owner)",
        "doc.owner\nrequire_publisher(user, doc)\nx(lambda: doc)\npublish(doc.owner)",
    ] {
        cases.push(Case::new(
            Python,
            body,
            Some(TaskState::Unknown(vec![DynamicCall, OpaqueCall])),
        ));
    }
    cases
}

#[test]
fn capture_escape_causes() {
    for case in escapes() {
        case.check();
    }
}

const PROVED: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const TRY: &str =
    "try:\n    require_publisher(user, doc)\nexcept Exception:\n    return\npublish(doc)";

fn positives() -> Vec<Case> {
    let mut cases = vec![Case::proved(Python, &format!("{TRY}\nf = lambda: doc"))];
    for g in [Typescript, Tsx] {
        for body in [
            "requirePublisher(user, doc); publish(doc); for (const i of k) { const f = () => doc; }",
            "for (const i of k) { const d = doc; } requirePublisher(user, doc); publish(doc);",
            "requirePublisher(user, doc); publish(doc); const f = function* () { yield doc; };",
            "await requirePublisher(user, doc); publish(doc); const f = async function* () { yield doc; };",
            "requirePublisher(user, doc); publish(doc); const o = { m() { return doc; } };",
            "try { requirePublisher(user, doc); } catch (e) { return; } publish(doc); const f = () => doc;",
        ] {
            cases.push(Case::proved(g, body));
        }
    }
    cases
}

/// The same right programs with the function before the sink. The model does not follow what
/// such a function does with the loaded row, so they are Unknown.
fn prices() -> Vec<Case> {
    let price = |g, body: &str, cause| {
        let mut case = Case::proved(g, body);
        case.want = Some(TaskState::Unknown(vec![cause]));
        case
    };
    let made = TRY.replace("doc)\nexcept", "doc)\n    f = lambda: doc\nexcept");
    assert_ne!(made, TRY);
    let mut cases = vec![price(Python, &made, MayMutation)];
    for g in [Typescript, Tsx] {
        for (body, cause) in [
            (
                "for (const i of k) { const f = () => doc; } requirePublisher(user, doc); publish(doc);",
                UnboundResource,
            ),
            (
                "requirePublisher(user, doc); const f = function* () { yield doc; }; publish(doc);",
                MayMutation,
            ),
            (
                "await requirePublisher(user, doc); const f = async function* () { yield doc; }; publish(doc);",
                MayMutation,
            ),
            (
                "requirePublisher(user, doc); const o = { m() { return doc; } }; publish(doc);",
                MayMutation,
            ),
            (
                "try { requirePublisher(user, doc); const f = () => doc; } catch (e) { return; } publish(doc);",
                MayMutation,
            ),
        ] {
            cases.push(price(g, body, cause));
        }
    }
    cases
}

#[test]
fn precision_rows_prove() {
    use veryn_core::{
        id::RepoPath,
        snapshot::{FileEntry, Language, PolicySource, Snapshot},
    };
    for case in positives().into_iter().chain(prices()) {
        case.check();
        if case.g == Python {
            continue;
        }
        // The cold route accepts .ts, .mts and .cts. Compare both
        // shared grammars to the identical source under the .ts path.
        let path = fixtures::path(Typescript);
        let policy = case.policy.replace(fixtures::path(case.g), path);
        let snapshot = Snapshot::new(
            [(
                RepoPath::new(path).unwrap(),
                FileEntry::new(case.source.as_str(), Language::TypeScript),
            )]
            .into(),
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
        );
        let report = veryn_verify::cold::analyze(&snapshot).unwrap();
        let states = report
            .obligations
            .iter()
            .map(|o| o.task.state.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            Some(states.as_slice()),
            case.want.as_ref().map(std::slice::from_ref),
            "{}",
            case.source
        );
    }
}

fn negatives() -> Vec<Case> {
    let mut cases = vec![];
    for g in [Typescript, Tsx] {
        cases.push(Case::new(
            g,
            "requirePublisher(user, doc); for (const i of k) { const d = other; doc = d; } publish(doc);",
            Some(CANDIDATE),
        ));
        for (write, sink) in [("doc = other", "doc"), ("doc.owner = other", "doc.owner")] {
            for shape in [
                format!("const f = () => {{ {write}; }}; x(f);"),
                format!("for (const i of k) {{ const f = () => {{ {write}; }}; x(f); }}"),
                format!("const f = function* () {{ {write}; yield 1; }}; x(f);"),
                format!("const f = async function* () {{ {write}; yield 1; }}; x(f);"),
                format!("const o = {{ m() {{ {write}; }} }}; x(o);"),
                format!("const f = async () => {{ {write}; }}; x(f);"),
            ] {
                let prefix = if shape.contains("async ") {
                    "await "
                } else {
                    ""
                };
                cases.push(Case::new(
                    g,
                    &format!("{prefix}requirePublisher(user, doc); {shape} publish({sink});"),
                    None,
                ));
            }
            cases.push(Case::new(g,&format!("await requirePublisher(user, doc); const f = () => {{ {write}; }}; x(f); publish({sink});"),None));
        }
        for shape in [
            "for (const i of k) { const f = () => i; }",
            "for (const i of k) { let f = () => doc; }",
            "const o = { a: doc, m() { return doc; } };",
            "const o = { doc, m() { return doc; } };",
            "const o = { [k]() { return doc; } };",
            "const o = { get m() { return doc; } };",
            "const o = { set m(v) { doc = v; } };",
            "const o = { ...k, m() { return doc; } };",
            "const o = { m() { return super.m(); } };",
        ] {
            cases.push(Case::new(
                g,
                &format!("{shape} requirePublisher(user, doc); publish(doc);"),
                None,
            ));
        }
    }
    for (write, sink) in [
        ("nonlocal doc\n    doc = other", "doc"),
        ("doc.owner = other", "doc.owner"),
    ] {
        let plain = format!("require_publisher(user, doc)\ndef f():\n    {write}\nx(f)");
        cases.push(Case::new(
            Python,
            &format!("{plain}\npublish({sink})"),
            None,
        ));
        cases.push(Case::new(
            Python,
            &format!(
                "try:\n    {}\nexcept Exception:\n    return\npublish({sink})",
                plain.replace('\n', "\n    ")
            ),
            None,
        ));
    }
    cases
}

fn handlers() -> Vec<Case> {
    let mut cases = vec![];
    for g in [Typescript, Tsx] {
        cases.push(Case::new(
            g,
            "try { requirePublisher(user, doc); } catch (e) {} publish(doc);",
            Some(CANDIDATE),
        ));
    }
    for body in [
        "try:\n    require_publisher(user, doc)\nexcept Exception:\n    pass\npublish(doc)",
        "try:\n    try:\n        require_publisher(user, doc)\n    except Exception:\n        return\nexcept:\n    pass\npublish(doc)",
    ] {
        cases.push(Case::new(Python, body, Some(CANDIDATE)));
    }
    for shadow in [
        "Exception = make()",
        "from m import Exception",
        "def Exception(): pass",
        "class Exception: pass",
        "def f(Exception): pass",
        "def f():\n    global Exception",
    ] {
        // Whatever the shadowing name holds, a failure of the check either
        // matches and returns, or leaves the function unmatched or through a
        // failing match, so publish runs only after the check returned.
        let mut case = Case::proved(Python, TRY);
        case.source = format!("{shadow}\n{}", case.source);
        cases.push(case);
        // The swallow twin: the shadowing name can hold the real Exception
        // class, so the handler may match and fall through to publish.
        let mut twin = Case::new(Python, &TRY.replace("return", "pass"), Some(CANDIDATE));
        twin.source = format!("{shadow}\n{}", twin.source);
        // With a loaded row the pair differs in the handler only, and it is a finding too.
        let mut loaded = Case::proved(Python, &TRY.replace("return", "pass"));
        loaded.source = format!("{shadow}\n{}", loaded.source);
        loaded.want = Some(CANDIDATE);
        cases.push(twin);
        cases.push(loaded);
    }
    cases
}

fn creation() -> Vec<Case> {
    [Typescript, Tsx]
        .into_iter()
        .flat_map(|g| {
            [
                "function* () { doc = other; yield 1; }",
                "() => { doc = other; }",
            ]
            .map(|value| {
                Case::new(
                    g,
                    &format!("requirePublisher(user, doc); const f = {value}; publish(doc);"),
                    None,
                )
            })
        })
        .collect()
}

#[test]
fn precision_negative_twins_never_prove() {
    for mut case in negatives() {
        case.check();
        // No false proof with a loaded row either. The function before the sink can refuse it
        // without the harm, so the exact answer is pinned on the first form only.
        case.source = fixtures::loaded(case.g, &case.source);
        let run = adapter::run(case.g, fixtures::path(case.g), &case.source, &case.policy);
        assert_eq!(run.outcomes.len(), 1, "{}", case.source);
        for (_, _, task) in run.checked() {
            assert_ne!(task.state, PROVED, "{}", case.source);
        }
    }
}

#[test]
fn typed_handler_propagates() {
    for case in handlers() {
        case.check();
    }
}

#[test]
fn generator_creation_is_not_a_call() {
    for case in creation() {
        case.check();
    }
}

#[test]
fn precision_output_is_repeatable() {
    for case in [
        positives(),
        prices(),
        negatives(),
        escapes(),
        creation(),
        handlers(),
    ]
    .into_iter()
    .flatten()
    {
        assert_eq!(case.check(), case.check());
    }
}
