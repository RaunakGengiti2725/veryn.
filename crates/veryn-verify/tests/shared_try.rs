//! Verdict pins for `try`/`catch`, `throw`, Python `try`/`except`/`else` and
//! `raise`, lowered by the shared route and checked by the permission checker.
//! Nothing is executed. A guard inside a `try` whose handler falls through to
//! the sink must never establish the requirement under the model, because a
//! failed guard reaches the sink through the handler. A sink inside a handler
//! that a failed guard can reach must never establish it either. The controls
//! show that the analysis still proves when every failure path leaves the
//! function.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use veryn_core::{
    evidence::UnknownCause,
    id::SiteKey,
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Tsx, Typescript};

const TS_GRAMMARS: [Grammar; 2] = [Typescript, Tsx];

const TS_HEAD: &str = "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\nexport function run(user, doc, x, k) {\n";
const TS_ASYNC_HEAD: &str = "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\nexport async function run(user, doc, x, k) {\n";
const PY_HEAD: &str = "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, x, k, E):\n";

fn ts(head: &str, body: &str, tail: bool) -> String {
    let tail = if tail { "\n  publish(doc);" } else { "" };
    format!("{head}  {body}{tail}\n}}\n")
}

fn py(body: &str, tail: bool) -> String {
    let tail = if tail { "\n    publish(doc)" } else { "" };
    format!("{PY_HEAD}    {body}{tail}\n")
}

#[derive(Clone, Copy, Debug)]
enum Want {
    Proof,
    /// Correct, but something between the check and the write costs the proof.
    Cost,
    Candidate,
    Gap,
    Dynamic,
    Unsupported,
}

use Want::{Candidate, Cost, Dynamic, Gap, Proof, Unsupported};

/// One table of bodies that share a grammar family, a function head and a
/// tail setting.
struct Table<'a> {
    name: &'a str,
    grammars: &'a [Grammar],
    head: &'a str,
    tail: bool,
    rows: &'a [(&'a str, Want)],
}

fn source(g: Grammar, head: &str, body: &str, tail: bool) -> String {
    match g {
        Python => py(body, tail),
        _ => ts(head, body, tail),
    }
}

/// A row that must prove loads `doc`, see [`fixtures::loaded`].
fn exec_row(g: Grammar, head: &str, body: &str, wants: &[Want]) -> Run {
    if !wants.iter().any(|want| matches!(want, Proof | Cost)) {
        return exec(g, head, body, true);
    }
    let text = fixtures::loaded(g, &source(g, head, body, true));
    run(g, fixtures::path(g), &text, &fixtures::policy(g))
}

fn exec(g: Grammar, head: &str, body: &str, tail: bool) -> Run {
    let source = source(g, head, body, tail);
    run(g, fixtures::path(g), &source, &fixtures::policy(g))
}

fn site(r: &Run, i: usize) -> &SiteKey {
    &r.lowered.inventory.mapped.index.calls[i].key
}

fn sink(r: &Run) -> usize {
    let calls = r.calls_named("publish");
    assert_eq!(calls.len(), 1);
    calls[0]
}

fn proof() -> TaskState {
    TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
}

fn state(o: &Outcome) -> Option<&TaskState> {
    match o {
        Outcome::Checked { task, .. } => Some(&task.state),
        _ => None,
    }
}

/// The single checked state, if the run has exactly one outcome and it is a
/// checked sink.
fn single_state(r: &Run) -> Option<&TaskState> {
    match r.outcomes.as_slice() {
        [o] => state(o),
        _ => None,
    }
}

/// The one state of a row that is right and loads its document.
fn settled(want: Want) -> TaskState {
    match want {
        Proof => proof(),
        Cost => TaskState::Unknown(vec![UnknownCause::MayMutation]),
        _ => unreachable!("{want:?} has no single state here"),
    }
}

/// Whether `r` matches `want` exactly.
fn matches(r: &Run, want: Want) -> bool {
    match want {
        Proof | Cost => single_state(r) == Some(&settled(want)),
        Candidate => single_state(r) == Some(&TaskState::Resolved(ResolvedClass::StaticCandidate)),
        Dynamic => single_state(r) == Some(&TaskState::Unknown(vec![UnknownCause::DynamicCall])),
        Unsupported => {
            single_state(r)
                == Some(&TaskState::Unknown(vec![
                    UnknownCause::UnsupportedConstruct,
                ]))
        }
        Gap => {
            r.outcomes
                == [Outcome::Gap {
                    site: site(r, sink(r)).clone(),
                    causes: [UnknownCause::UnsupportedConstruct].into(),
                }]
        }
    }
}

/// Whether `r` has exactly `wants.len()` outcomes and outcome `n` matches
/// `wants[n]`. Only `Proof` and `Cost` appear in a row with more than one want.
fn matches_all(r: &Run, wants: &[Want]) -> bool {
    match wants {
        [want] => matches(r, *want),
        _ => {
            assert!(
                wants.iter().all(|w| matches!(w, Proof | Cost)),
                "only Proof and Cost may appear in a multi-want row"
            );
            r.outcomes.len() == wants.len()
                && r.outcomes
                    .iter()
                    .zip(wants)
                    .all(|(o, w)| state(o) == Some(&settled(*w)))
        }
    }
}

/// Runs every never-prove table. The first pass collects every (grammar,
/// body) with a proof anywhere in its outcomes and asserts there are none.
/// The second pass asserts the exact pinned outcome.
fn check_never(tables: &[Table<'_>]) {
    let proof = proof();
    let mut runs = Vec::new();
    let mut proved = Vec::new();
    for t in tables {
        for &g in t.grammars {
            for &(body, want) in t.rows {
                let r = exec(g, t.head, body, t.tail);
                if r.outcomes.iter().any(|o| state(o) == Some(&proof)) {
                    proved.push(format!("{}: {g:?} body {body:?}: {:?}", t.name, r.outcomes));
                }
                runs.push((t.name, g, body, want, r));
            }
        }
    }
    assert!(
        proved.is_empty(),
        "EstablishedUnderModel for never-prove bodies:\n{}",
        proved.join("\n")
    );
    for (name, g, body, want, r) in &runs {
        assert!(
            matches(r, *want),
            "{name}: {g:?} body {body:?}: want {want:?}, observed {:?}",
            r.outcomes
        );
    }
}

// Sink after the try: the tail `publish(doc);` (tail = true).
const TS_NEVER: &[(&str, Want)] = &[
    ("try { requirePublisher(user, doc); } catch {}", Candidate),
    (
        "try { requirePublisher(user, doc); } catch (e) { k = e; }",
        Candidate,
    ),
    // Await requires an async declaration, even inside a protected region.
    ("try { await requirePublisher(user, doc); } catch {}", Gap),
    ("try { await requirePublisher?.(user, doc); } catch {}", Gap),
    (
        "try { x ?? requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    (
        "try { (x?.y).z(requirePublisher(user, doc)); } catch {}",
        Candidate,
    ),
    // `catch (e)` binds an opaque exception value, and producing it can itself
    // fail into the outer handler, so the first row below stays Candidate even
    // if a rethrow wrongly left the function. The binding-free row
    // `catch { throw k; }` is the one that isolates the rethrow edge to the
    // outer handler.
    (
        "try { try { requirePublisher(user, doc); } catch (e) { throw e; } } catch {}",
        Candidate,
    ),
    (
        "try { try { requirePublisher(user, doc); } catch { throw k; } } catch {}",
        Candidate,
    ),
    (
        "try { requirePublisher(user, doc); } catch (e) { if (k) { throw e; } }",
        Candidate,
    ),
    (
        "for (const a of x) { try { requirePublisher(user, doc); } catch { continue; } }",
        Candidate,
    ),
    (
        "while (k) { try { requirePublisher(user, doc); break; } catch {} }",
        Candidate,
    ),
    // Member writes are not lowered on the shared route yet, so this is a
    // fail-closed Gap that a later milestone migrates under D231.
    ("try { x.y = requirePublisher(user, doc); } catch {}", Gap),
    (
        "try { k = x.y; requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    ("try { throw k; } catch {}", Candidate),
    (
        "try { if (k) { throw x; } requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    (
        "try { throw x; requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    (
        "try { var requirePublisher = k; } catch {} requirePublisher(user, doc);",
        Gap,
    ),
    (
        "try { k = 1; } catch {} var requirePublisher = k; requirePublisher(user, doc);",
        Gap,
    ),
    (
        "try { requirePublisher(user, doc); } catch (requirePublisher) { requirePublisher(user, doc); }",
        Gap,
    ),
    (
        "try { requirePublisher(user, doc); } catch (e) { var e = k; e(user, doc); }",
        Dynamic,
    ),
    ("try { requirePublisher(user, doc); } catch ({ m }) {}", Gap),
    (
        "try { for (const a of x) { requirePublisher(user, doc); } } catch {}",
        Candidate,
    ),
    (
        "try { requirePublisher(user, doc); } catch { try { k = x.y; } catch { throw k; } }",
        Candidate,
    ),
    (
        "try { requirePublisher(k, doc); } catch { requirePublisher(user, k); }",
        Candidate,
    ),
    // `await` in a non-async function is invalid TypeScript, so no Proof here
    // may depend on it (D343).
    ("await requirePublisher(user, doc);", Gap),
];

// Sink inside a handler that a failed guard reaches (tail = false).
const TS_HANDLER_NEVER: &[(&str, Want)] = &[
    (
        "try { requirePublisher(user, doc); } catch { publish(doc); return; }",
        Candidate,
    ),
    (
        "try { requirePublisher(user, doc); } catch { publish(doc); }",
        Candidate,
    ),
    (
        "try { requirePublisher(user, doc); k = x.y; } catch { publish(doc); }",
        Candidate,
    ),
    (
        "try { try { requirePublisher(user, doc); } catch { publish(doc); } } catch {}",
        Candidate,
    ),
    (
        "try { requirePublisher(user, doc); } catch (e) { try { throw e; } catch { publish(doc); } }",
        Candidate,
    ),
];

// tail = true
const PY_NEVER: &[(&str, Want)] = &[
    (
        "try:\n        require_publisher(user, doc)\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except ValueError:\n        pass",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except ValueError as e:\n        k = e",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except ValueError:\n        pass\n    except:\n        raise",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except ValueError:\n        raise\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        k = x.y\n    except ValueError:\n        pass\n    else:\n        require_publisher(user, doc)",
        Candidate,
    ),
    (
        "try:\n        if not require_publisher(user, doc):\n            return\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        v = [1][0]\n        require_publisher(user, doc)\n    except:\n        pass",
        Candidate,
    ),
    (
        "for a in x:\n        try:\n            require_publisher(user, doc)\n        except:\n            continue",
        Candidate,
    ),
    (
        "try:\n        try:\n            require_publisher(user, doc)\n        except E:\n            raise\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        try:\n            require_publisher(user, doc)\n        except:\n            raise x\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        raise x\n    except:\n        pass",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except E as require_publisher:\n        pass\n    require_publisher(user, doc)",
        Gap,
    ),
    // An unresolved builtin exception name fails closed as a whole-owner Gap
    // (D308(3), D312), while an `except` expression that lowers is analysed,
    // and its handler is reachable, so the `except make()` row is Candidate.
    (
        "try:\n        require_publisher(user, doc)\n    except make():\n        pass",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except* E:\n        pass",
        Gap,
    ),
    // A builtin exception name that is not a local gets an opaque type
    // token for the two-way match; swallowing it stays a candidate.
    (
        "try:\n        require_publisher(user, doc)\n    except KeyError:\n        pass",
        Candidate,
    ),
    (
        "while k:\n        try:\n            require_publisher(user, doc)\n            break\n        except:\n            pass",
        Candidate,
    ),
    // Member writes are not lowered on the shared route yet, so this is a
    // fail-closed Gap that a later milestone migrates under D231.
    (
        "try:\n        x.y = require_publisher(user, doc)\n    except:\n        pass",
        Gap,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except E as e:\n        pass\n    e(user, doc)",
        Gap,
    ),
];

// tail = false
const PY_HANDLER_NEVER: &[(&str, Want)] = &[
    (
        "try:\n        require_publisher(user, doc)\n    except:\n        publish(doc)\n        return",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except ValueError:\n        publish(doc)\n        return",
        Candidate,
    ),
    (
        "try:\n        require_publisher(user, doc)\n        k = x.y\n    except:\n        publish(doc)",
        Candidate,
    ),
];

// tail = true
const TS_CTRL: &[(&str, &[Want])] = &[
    ("requirePublisher(user, doc);", &[Proof]),
    (
        "try { requirePublisher(user, doc); } catch { return; }",
        &[Proof],
    ),
    (
        "try { requirePublisher(user, doc); } catch (e) { throw e; }",
        &[Proof],
    ),
    (
        "try { try { requirePublisher(user, doc); } catch { throw k; } } catch { return; }",
        &[Proof],
    ),
    (
        "requirePublisher(user, doc); try { k = x.y; } catch {}",
        &[Cost],
    ),
    (
        "try { k = x.y; } catch { return; } requirePublisher(user, doc);",
        &[Proof],
    ),
    (
        "try { k = x.y; } catch {} requirePublisher(user, doc);",
        &[Proof],
    ),
    (
        "try { requirePublisher(user, doc); publish(doc); } catch { return; }",
        &[Proof, Cost],
    ),
];

// tail = true
const PY_CTRL: &[(&str, &[Want])] = &[
    (
        "try:\n        require_publisher(user, doc)\n    except:\n        return",
        &[Proof],
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except:\n        raise",
        &[Proof],
    ),
    (
        "try:\n        try:\n            require_publisher(user, doc)\n        except:\n            raise x\n    except:\n        return",
        &[Proof],
    ),
    (
        "try:\n        k = x.y\n    except E:\n        return\n    else:\n        require_publisher(user, doc)",
        &[Proof],
    ),
    (
        "require_publisher(user, doc)\n    try:\n        k = x.y\n    except:\n        pass",
        &[Cost],
    ),
];

#[test]
fn try_never_proves_ts() {
    check_never(&[
        Table {
            name: "TS_NEVER",
            grammars: &TS_GRAMMARS,
            head: TS_HEAD,
            tail: true,
            rows: TS_NEVER,
        },
        Table {
            name: "TS_HANDLER_NEVER",
            grammars: &TS_GRAMMARS,
            head: TS_HEAD,
            tail: false,
            rows: TS_HANDLER_NEVER,
        },
    ]);
}

/// The exception class or the collection is a parameter. Matching the class or
/// reading the element gives it away, and it may reach `doc`. The tables above
/// hold the same bodies with a builtin class or a local list.
const PY_GIVEN: &[(&str, Want)] = &[
    (
        "try:\n        require_publisher(user, doc)\n    except E:\n        pass",
        Unsupported,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except E as e:\n        k = e",
        Unsupported,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except E:\n        pass\n    except:\n        raise",
        Unsupported,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except E:\n        raise\n    except:\n        pass",
        Unsupported,
    ),
    (
        "try:\n        k = x.y\n    except E:\n        pass\n    else:\n        require_publisher(user, doc)",
        Unsupported,
    ),
    (
        "try:\n        v = x[k]\n        require_publisher(user, doc)\n    except:\n        pass",
        Unsupported,
    ),
    (
        "try:\n        require_publisher(user, doc)\n    except x[k]:\n        pass",
        Unsupported,
    ),
];

const PY_HANDLER_GIVEN: &[(&str, Want)] = &[(
    "try:\n        require_publisher(user, doc)\n    except E:\n        publish(doc)\n        return",
    Unsupported,
)];

#[test]
fn try_parameter_class_gives_caller_objects_away() {
    check_never(&[
        Table {
            name: "PY_GIVEN",
            grammars: &[Python],
            head: PY_HEAD,
            tail: true,
            rows: PY_GIVEN,
        },
        Table {
            name: "PY_HANDLER_GIVEN",
            grammars: &[Python],
            head: PY_HEAD,
            tail: false,
            rows: PY_HANDLER_GIVEN,
        },
    ]);
}

#[test]
fn try_never_proves_python() {
    check_never(&[
        Table {
            name: "PY_NEVER",
            grammars: &[Python],
            head: PY_HEAD,
            tail: true,
            rows: PY_NEVER,
        },
        Table {
            name: "PY_HANDLER_NEVER",
            grammars: &[Python],
            head: PY_HEAD,
            tail: false,
            rows: PY_HANDLER_NEVER,
        },
    ]);
}

/// Grammars, function head and rows of one control table.
type ControlTable<'a> = (&'a [Grammar], &'a str, &'a [(&'a str, &'a [Want])]);

#[test]
fn try_controls() {
    let tables: [ControlTable<'_>; 2] = [
        (&TS_GRAMMARS, TS_HEAD, TS_CTRL),
        (&[Python], PY_HEAD, PY_CTRL),
    ];
    let mut wrong = Vec::new();
    for (grammars, head, rows) in tables {
        for &g in grammars {
            for &(body, wants) in rows {
                let r = exec_row(g, head, body, wants);
                if !matches_all(&r, wants) {
                    let states: Vec<_> = r.outcomes.iter().map(state).collect();
                    wrong.push(format!(
                        "{g:?} body {body:?}: want {wants:?}, observed {states:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// Synchronous guards establish the fact before a reachable sink.
const TS_ASYNC: &[(&str, Want)] = &[
    (
        "try { await requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    (
        "try { await requirePublisher?.(user, doc); } catch {}",
        Candidate,
    ),
    ("requirePublisher(user, doc);", Proof),
    (
        "try { requirePublisher(user, doc); } catch { return; }",
        Proof,
    ),
    (
        "try { await requirePublisher(user, doc); } catch { return; }",
        Proof,
    ),
];

#[test]
fn try_async_owner_gaps() {
    for g in TS_GRAMMARS {
        for &(body, want) in TS_ASYNC {
            let r = exec_row(g, TS_ASYNC_HEAD, body, &[want]);
            assert!(
                matches(&r, want),
                "{g:?} async body {body:?}: want {want:?}, observed {:?}",
                r.outcomes
            );
        }
    }
}

#[test]
fn try_repeatable() {
    let cases: [(Grammar, &str); 6] = [
        (Typescript, "try { requirePublisher(user, doc); } catch {}"),
        (
            Typescript,
            "try { requirePublisher(user, doc); } catch { return; }",
        ),
        (Tsx, "try { requirePublisher(user, doc); } catch {}"),
        (
            Tsx,
            "try { requirePublisher(user, doc); } catch { return; }",
        ),
        (
            Python,
            "try:\n        require_publisher(user, doc)\n    except:\n        pass",
        ),
        (
            Python,
            "try:\n        require_publisher(user, doc)\n    except KeyError:\n        pass",
        ),
    ];
    for (g, body) in cases {
        let head = if g == Python { PY_HEAD } else { TS_HEAD };
        let (a, b) = (exec(g, head, body, true), exec(g, head, body, true));
        assert_eq!(a.outcomes, b.outcomes, "{g:?} body {body:?}: outcomes");
        assert_eq!(a.inputs, b.inputs, "{g:?} body {body:?}: inputs");
    }
}
