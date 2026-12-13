use super::events::{Event, Outcome, Reason, Simulator};
use super::{BASIC, BASIC_COUNTS, CP01, analyze, change, expected, rename, run, snapshot};
use serde::Deserialize;
use serde_json::json;
use std::process::Output;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    version: String,
    session: String,
    kind: String,
    path: String,
    snapshot: String,
}

fn decode(bytes: &[u8]) -> Result<Event, Reason> {
    // Serde also accepts positional arrays for structs. Require an object
    // and decode directly from bytes so duplicate fields remain visible.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(Reason::Malformed);
    }
    let wire: Wire = serde_json::from_slice(bytes).map_err(|_| Reason::Malformed)?;
    if wire.version != "local/1" {
        return Err(Reason::Schema);
    }
    Event::new(&wire.session, &wire.kind, &wire.path, &wire.snapshot)
}

#[derive(Debug, PartialEq, Eq)]
enum Delivery {
    Disabled,
    Handled(Outcome),
}

#[derive(Default)]
struct Session(Simulator);

impl Session {
    fn handle(&mut self, enabled: bool, bytes: &[u8], read: impl FnOnce() -> Output) -> Delivery {
        if !enabled {
            return Delivery::Disabled;
        }
        match decode(bytes) {
            Ok(event) => Delivery::Handled(self.0.respond(Ok(event), &read())),
            Err(reason) => Delivery::Handled(Outcome::Unavailable(reason)),
        }
    }

    fn check(&mut self, bytes: &[u8], report: Option<&Output>, want: Delivery) {
        let mut reads = 0;
        let got = self.handle(want != Delivery::Disabled, bytes, || {
            reads += 1;
            report.expect("unexpected report read").clone()
        });
        assert_eq!(reads, usize::from(report.is_some()));
        assert_eq!(got, want);
    }

    fn accept(&mut self, event: &str, out: &Output, want: Outcome) {
        self.check(event.as_bytes(), Some(out), Delivery::Handled(want));
    }

    fn reject(&mut self, bytes: &[u8], reason: Reason) {
        self.check(bytes, None, Delivery::Handled(Outcome::Unavailable(reason)));
    }
}

fn edit(out: &Output, path: &str) -> String {
    json!({
        "version": "local/1", "session": "one", "kind": "before_edit",
        "path": path, "snapshot": snapshot(out)
    })
    .to_string()
}

#[test]
fn opt_in_disabled_is_inert() {
    let out = analyze(BASIC);
    let event = edit(&out, "a.ts");
    let mut session = Session::default();
    for bytes in [event.as_bytes(), b"\xff", br#"{"enabled":true}"#] {
        session.check(bytes, None, Delivery::Disabled);
    }
    session.accept(&event, &out, expected(BASIC_COUNTS, "a.ts"));
    session.check(event.as_bytes(), None, Delivery::Disabled);
    session.accept(&event, &out, Outcome::Silent);
}

#[test]
fn opt_in_wire_shapes() {
    let out = analyze(BASIC);
    let event = edit(&out, "a.ts");
    let mut session = Session::default();
    let id = snapshot(&out);
    for bad in [
        format!(r#"["local/1","one","before_edit","a.ts","{id}"]"#),
        format!("{event}{event}"),
        format!("{event}!"),
        event.replace('{', r#"{"enabled":true,"#),
        event.replace('{', r#"{"path":"a.ts","#),
        event.replace('{', r#"{"p\u0061th":"b.ts","#),
        event.replace('{', r#"{"version":"local/1","#),
        event.replace(r#""a.ts""#, "null"),
        event.replace(r#""one""#, "1"),
        event.replace(r#""kind":"before_edit","#, ""),
    ] {
        session.reject(bad.as_bytes(), Reason::Malformed);
    }
    for bad in [b" \n\t".as_slice(), b"\xff", b"null", b"{}"] {
        session.reject(bad, Reason::Malformed);
    }
    let reordered = format!(
        " \n{{\"snapshot\":\"{id}\",\"path\":\"\\u0061.ts\",\"session\":\"one\",\
        \"version\":\"local/1\",\"kind\":\"before_edit\"}}\t"
    );
    session.accept(&reordered, &out, expected(BASIC_COUNTS, "a.ts"));
    session.accept(&event, &out, Outcome::Silent);
    let named = rename(&out, "雪.ts");
    let literal = edit(&named, "雪.ts");
    session.accept(&literal, &named, expected(BASIC_COUNTS, "雪.ts"));
    session.accept(&literal.replace('雪', "\\u96ea"), &named, Outcome::Silent);
}

#[test]
fn opt_in_version_compatibility() {
    let out = analyze(BASIC);
    let event = edit(&out, "a.ts");
    let mut session = Session::default();
    for (field, value, reason) in [
        ("local/1", "local/2", Reason::Schema),
        ("local/1", "local/1 ", Reason::Schema),
        ("before_edit", "other", Reason::UnsupportedEvent),
        ("one", " ", Reason::MissingIdentity),
        (&snapshot(&out), "bad", Reason::MissingIdentity),
        ("a.ts", "../a.ts", Reason::InvalidPath),
    ] {
        session.reject(event.replace(field, value).as_bytes(), reason);
    }
    session.accept(&event, &out, expected(BASIC_COUNTS, "a.ts"));
}

#[test]
fn opt_in_retry_and_repeat() {
    let out = analyze(BASIC);
    let event = edit(&out, "a.ts");
    let stale = change(&out, |r| {
        r["inputs"]["snapshot"] = json!(snapshot(&analyze(CP01)))
    });
    let mut session = Session::default();
    session.accept(&event, &stale, Outcome::Unavailable(Reason::Stale));
    session.accept(
        &event.replace("before_edit", "after_edit"),
        &out,
        Outcome::Silent,
    );
    session.accept(&event, &out, expected(BASIC_COUNTS, "a.ts"));
    session.accept(&event, &stale, Outcome::Unavailable(Reason::Stale));
    session.accept(&event, &out, Outcome::Silent);
    session.accept(
        &event.replace("one", "one "),
        &out,
        expected(BASIC_COUNTS, "a.ts"),
    );
}

#[test]
fn opt_in_exact_briefs() {
    for (root, path, counts) in [
        (BASIC, "a.ts", BASIC_COUNTS),
        (
            CP01,
            "src/workspace.ts",
            "coverage=partial Unknown=1@27:9 StaticCandidate=1@20:9 EstablishedUnderModel=1@12:9",
        ),
    ] {
        let compact = analyze(root);
        let pretty = run(&["analyze", root, "--format", "json", "--pretty"]);
        assert_ne!(compact.stdout, pretty.stdout);
        let event = edit(&compact, path);
        assert!(
            include_str!("../../../../docs/hooks-contract.md")
                .lines()
                .any(|line| line == format!("{counts} \"{path}\""))
        );
        for out in [&compact, &pretty] {
            let mut session = Session::default();
            session.accept(&event, out, expected(counts, path));
            if root == BASIC {
                session.accept(&edit(out, "b.ts"), out, Outcome::Silent);
            } else {
                session.accept(
                    &edit(out, "src2/workspace.ts"),
                    out,
                    Outcome::Unavailable(Reason::Unlisted),
                );
            }
        }
    }
}

#[test]
fn opt_in_rejects_bad_reports() {
    let out = analyze(BASIC);
    let event = edit(&out, "a.ts");
    for (bad, reason) in [
        (
            change(&out, |r| r["schema"] = json!("future")),
            Reason::Schema,
        ),
        (
            change(&out, |r| r["analyzer"]["ir_version"] = json!(u32::MAX)),
            Reason::Malformed,
        ),
        (run(&["analyze"]), Reason::Exit(Some(64))),
        (
            run(&["analyze", &format!("{BASIC}/absent"), "--format", "json"]),
            Reason::Exit(Some(1)),
        ),
    ] {
        let mut session = Session::default();
        session.accept(&event, &bad, Outcome::Unavailable(reason));
        session.accept(&event, &out, expected(BASIC_COUNTS, "a.ts"));
        session.accept(&event, &out, Outcome::Silent);
    }
}
