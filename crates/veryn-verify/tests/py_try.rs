//! Inert Python try statements on the shared route, with the conformance
//! policy shape: guard `require_publisher` (kind throws), sink `publish`.
//! Each case is one entrypoint `entry`; the verdict is that of `publish#0`.
//! A typed handler is a two-way match: it may catch, or the exception may
//! continue to the next handler or out of the try statement. Looking up or
//! matching a handler type can itself raise, which also leaves the try
//! statement. Nothing is executed.

use veryn_core::{
    evidence::UnknownCause::UnsupportedConstruct,
    id::RepoPath,
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Typescript};
use veryn_verify::{bind::shared, cold, policy};

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const SC: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn unsupported() -> TaskState {
    TaskState::Unknown(vec![UnsupportedConstruct])
}

const PY_HEAD: &str = "from docflow.auth import AccessDenied, require_publisher\n\
from docflow.store import publish\n\n\ndef entry(user, doc):\n";
const TS_HEAD: &str = "import { AccessDenied, requirePublisher } from \"./auth\";\n\
import { publish } from \"./store\";\n\nexport function entry(user, doc) {\n";

fn policy_text(g: Grammar) -> String {
    let (file, auth, guard, store) = if g == Python {
        (
            "cases.py",
            "docflow.auth",
            "require_publisher",
            "docflow.store",
        )
    } else {
        ("cases.ts", "./auth", "requirePublisher", "./store")
    };
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "entry" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
"#
    )
}

/// Runs the shared route exactly as the conformance adapter does.
fn report(g: Grammar, text: &str) -> Report {
    let rules = policy_text(g);
    let parsed = policy::parse(&rules).expect("policy");
    let (name, language) = match g {
        Python => ("cases.py", Language::Python),
        _ => ("cases.ts", Language::TypeScript),
    };
    let file = RepoPath::new(name).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let case = Snapshot::new(
        [(file.clone(), FileEntry::new(text, language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules.as_str()),
    );
    let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
    inputs.snapshot = *case.digest();
    shared::report(g, &file, text.as_bytes(), &parsed, inputs).expect("report")
}

/// The verdict of the single sink obligation `publish#0` of `entry`.
fn sink(g: Grammar, body: &str) -> TaskState {
    let head = if g == Python { PY_HEAD } else { TS_HEAD };
    let r = report(g, &format!("{head}{body}"));
    let [f] = r.obligations.as_slice() else {
        panic!(
            "{g:?}: expected one obligation, got {}\n{body}",
            r.obligations.len()
        );
    };
    let site = &f.task.obligation.site;
    assert_eq!(
        (site.callee_hint(), site.ordinal()),
        ("publish", 0),
        "{body}"
    );
    f.task.state.clone()
}

fn py(body: &str) -> TaskState {
    sink(Python, body)
}

const T1: &str = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    publish(doc)
";
const T2: &str = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    publish(doc)
";
const T3: &str = "    try:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
    except Exception:
        pass
    publish(doc)
";
const T5_RETURN: &str = "    try:
        require_publisher(user, doc)
    except:
        return
    publish(doc)
";
const T5_PASS: &str = "    try:
        require_publisher(user, doc)
    except:
        pass
    publish(doc)
";
const T6: &str = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        raise
    publish(doc)
";
const T7_HANDLER: &str = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        publish(doc)
";
const T7_FINALLY: &str = "    try:
        require_publisher(user, doc)
    finally:
        publish(doc)
";

/// Two handlers inside an outer swallowing try. `name` is the first
/// handler's type and `outer` the outer handler's body.
fn two_handlers(name: &str, outer: Option<&str>) -> String {
    let inner = format!(
        "try:\n    require_publisher(user, doc)\nexcept {name}:\n    return\nexcept:\n    return\n"
    );
    let mut body = String::new();
    match outer {
        Some(outer) => {
            body.push_str("    try:\n");
            for line in inner.lines() {
                body.push_str(&format!("        {line}\n"));
            }
            body.push_str(&format!("    except Exception:\n        {outer}\n"));
        }
        None => {
            for line in inner.lines() {
                body.push_str(&format!("    {line}\n"));
            }
        }
    }
    body.push_str("    publish(doc)\n");
    body
}

#[test]
fn py_typed_handler_exit_proves() {
    assert_eq!(py(T1), EUM);
}

#[test]
fn py_typed_handler_swallow_is_candidate() {
    assert_eq!(py(T2), SC);
}

/// The soundness case: an exception the inner handler does not match
/// escapes to the outer handler, which swallows it and reaches the sink.
#[test]
fn py_unmatched_exception_reaches_outer_swallow() {
    let state = py(T3);
    assert_ne!(state, EUM);
    assert_eq!(state, SC);
}

/// Every failure leaves the function: a matched one returns, an unmatched
/// one propagates.
#[test]
fn py_wrong_type_handler_still_exits() {
    let body = T1.replace("AccessDenied", "ValueError");
    assert_eq!(py(&body), EUM);
}

#[test]
fn py_bare_handlers() {
    assert_eq!(py(T5_RETURN), EUM);
    assert_eq!(py(T5_PASS), SC);
}

#[test]
fn py_handler_reraises() {
    assert_eq!(py(T6), EUM);
}

#[test]
fn py_sink_in_handler_or_finally() {
    assert_eq!(py(T7_HANDLER), SC);
    assert_eq!(py(T7_FINALLY), SC);
}

/// The else body runs only when the try body completed normally.
#[test]
fn py_try_else() {
    let body = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        pass
    else:
        publish(doc)
";
    assert_eq!(py(body), EUM);
}

#[test]
fn py_handler_shapes_measured() {
    assert_eq!(py(&T1.replace("AccessDenied:", "AccessDenied as e:")), EUM);
    // A tuple type is still visited as a value, which is refused.
    let tuple = T1.replace("AccessDenied:", "(AccessDenied, ValueError):");
    assert_eq!(py(&tuple), unsupported());
    // `except*` is not admitted.
    let star = py(&T1.replace("except AccessDenied:", "except* AccessDenied:"));
    assert_ne!(star, EUM);
    assert_eq!(star, unsupported());
}

/// If looking up or matching a handler type raises, the new exception
/// leaves the whole try statement and skips the later handlers. Here an
/// outer handler swallows it and the sink runs, so the bare inner handler
/// must not hide that path. This holds for an unbound name (NameError) and
/// for a bound one (a TypeError if it is not an exception class).
#[test]
fn py_failing_handler_type_skips_later_handlers() {
    for name in ["AccessDenid", "AccessDenied"] {
        let state = py(&two_handlers(name, Some("pass")));
        assert_ne!(state, EUM, "{name}");
        assert_eq!(state, SC, "{name}");
    }
}

/// Controls for the case above: when no path can reach the sink after a
/// failed check, every handler shape still proves.
#[test]
fn py_handler_type_failures_that_leave_the_function_prove() {
    // No outer handler: every failure leaves the function.
    assert_eq!(py(&two_handlers("AccessDenid", None)), EUM);
    // The outer handler also returns.
    assert_eq!(py(&two_handlers("AccessDenid", Some("return"))), EUM);
    // Two typed handlers that both return, then propagation out.
    let body = "    try:
        require_publisher(user, doc)
    except AccessDenied:
        return
    except ValueError:
        return
    publish(doc)
";
    assert_eq!(py(body), EUM);
}

/// A local handler type is still read as a value: a bound parameter
/// lowers, a local that is unassigned at the handler is refused. The second
/// assertion is a precision pin, not a soundness check: proving it would be
/// correct (the UnboundLocalError leaves the try statement, then the
/// function), but local reads keep their normal initialization checks.
#[test]
fn py_local_handler_types_are_values() {
    assert_eq!(py(&T1.replace("AccessDenied:", "user:")), EUM);
    let later = format!("{}    kind = user\n", T1.replace("AccessDenied:", "kind:"));
    assert_eq!(py(&later), unsupported());
}

/// TypeScript has no typed catch, so it is compared only where the texts
/// mean the same. Test 3 has no TypeScript twin: the equivalent inner
/// `catch (e) { if (e instanceof AccessDenied) return; throw e; }` does not
/// lower on the shared route (Unknown), and a catch-all inner handler is a
/// different program.
#[test]
fn py_try_rows_match_ts() {
    let ts = |body: &str| sink(Typescript, body);
    let pairs = [
        (
            T1,
            "  try {\n    requirePublisher(user, doc);\n  } catch (e) {\n    return;\n  }\n  publish(doc);\n}\n",
        ),
        (
            T2,
            "  try {\n    requirePublisher(user, doc);\n  } catch (e) {}\n  publish(doc);\n}\n",
        ),
        (
            T5_RETURN,
            "  try {\n    requirePublisher(user, doc);\n  } catch {\n    return;\n  }\n  publish(doc);\n}\n",
        ),
        (
            T5_PASS,
            "  try {\n    requirePublisher(user, doc);\n  } catch {}\n  publish(doc);\n}\n",
        ),
        (
            T6,
            "  try {\n    requirePublisher(user, doc);\n  } catch (e) {\n    throw e;\n  }\n  publish(doc);\n}\n",
        ),
        (
            T7_HANDLER,
            "  try {\n    requirePublisher(user, doc);\n  } catch (e) {\n    publish(doc);\n  }\n}\n",
        ),
        (
            T7_FINALLY,
            "  try {\n    requirePublisher(user, doc);\n  } finally {\n    publish(doc);\n  }\n}\n",
        ),
    ];
    for (p, t) in pairs {
        assert_eq!(py(p), ts(t), "{p}");
    }
    let t3 = "  try {\n    try {\n      requirePublisher(user, doc);\n    } catch (e) {\n      if (e instanceof AccessDenied) return;\n      throw e;\n    }\n  } catch (e) {}\n  publish(doc);\n}\n";
    assert_eq!(ts(t3), unsupported());
}
