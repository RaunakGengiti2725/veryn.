use super::{Provider, Response, advisory};
use serde_json::json;
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender},
    time::Instant,
};

const STOPPED: &str = "hook timed out or stopped";
pub(super) type Output = (Response, Vec<&'static str>);
pub(super) type Updates = Sender<(Instant, Update)>;

#[derive(Clone, Copy)]
pub(super) enum Delivery {
    Tool(&'static str),
    CursorWrite,
}

impl Delivery {
    pub(super) fn tool(provider: Provider, event: &str) -> Result<Self, &'static str> {
        match (provider, event) {
            (Provider::Claude | Provider::Codex, "PreToolUse") => Ok(Self::Tool("PreToolUse")),
            (Provider::Claude | Provider::Codex, "PostToolUse") => Ok(Self::Tool("PostToolUse")),
            _ => Err("unsupported hook event"),
        }
    }

    fn render(self, text: &str) -> String {
        let context = advisory(text);
        match self {
            Self::Tool(event) => json!({"hookSpecificOutput": {
                "hookEventName": event,
                "additionalContext": context
            }}),
            Self::CursorWrite => json!({"additional_context": context}),
        }
        .to_string()
    }
}

pub(super) enum Update {
    Validated(Delivery),
    Finished(Output),
}

// Both stages share one deadline. A queued update can already be late when
// the main thread resumes, so compare its send time to the same deadline.
pub(super) fn wait(rx: Receiver<(Instant, Update)>, deadline: Instant) -> Output {
    let mut delivery = None;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok((sent, update)) if sent <= deadline => match update {
                Update::Validated(event) => delivery = Some(event),
                Update::Finished((response, warnings)) => {
                    let response = response
                        .map(|text| text.zip(delivery).map(|(text, event)| event.render(&text)));
                    return (response, warnings);
                }
            },
            Err(RecvTimeoutError::Disconnected) => return (Err(STOPPED), Vec::new()),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {
                let context = delivery.map(|event| event.render("Unknown, time budget"));
                return (Ok(context), vec![STOPPED]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{sync::mpsc, time::Duration};

    fn timeout(event: Delivery) -> Value {
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now();
        tx.send((deadline, Update::Validated(event))).unwrap();
        let (line, warnings) = wait(rx, deadline);
        assert_eq!(warnings, ["hook timed out or stopped"]);
        serde_json::from_str(&line.unwrap().unwrap()).unwrap()
    }

    #[test]
    fn timeout_preserves_provider_envelope() {
        let text = "veryn. (advisory, not a review): Unknown, time budget";
        for provider in [Provider::Claude, Provider::Codex] {
            for event in ["PreToolUse", "PostToolUse"] {
                assert_eq!(
                    timeout(Delivery::tool(provider, event).unwrap()),
                    json!({"hookSpecificOutput": {
                        "hookEventName": event,
                        "additionalContext": text
                    }})
                );
            }
        }
        assert_eq!(
            timeout(Delivery::CursorWrite),
            json!({"additional_context": text})
        );
    }

    #[test]
    fn timeout_before_validation_stays_silent() {
        let deadline = Instant::now();
        let (tx, rx) = mpsc::channel();
        assert_eq!(wait(rx, deadline), (Ok(None), vec![STOPPED]));
        drop(tx);

        let (tx, rx) = mpsc::channel();
        tx.send((
            deadline + Duration::from_nanos(1),
            Update::Validated(Delivery::CursorWrite),
        ))
        .unwrap();
        assert_eq!(wait(rx, deadline), (Ok(None), vec![STOPPED]));
    }

    #[test]
    fn disconnected_worker_does_not_report_a_timeout_advisory() {
        for validated in [false, true] {
            let (tx, rx) = mpsc::channel();
            if validated {
                tx.send((Instant::now(), Update::Validated(Delivery::CursorWrite)))
                    .unwrap();
            }
            drop(tx);
            assert_eq!(wait(rx, Instant::now()), (Err(STOPPED), vec![]));
        }
    }

    #[test]
    fn late_worker_cannot_emit_twice() {
        let deadline = Instant::now();
        for already_queued in [false, true] {
            let (tx, rx) = mpsc::channel();
            tx.send((deadline, Update::Validated(Delivery::CursorWrite)))
                .unwrap();
            let late = || {
                (
                    deadline + Duration::from_nanos(1),
                    Update::Finished((Ok(Some("late".into())), vec![])),
                )
            };
            if already_queued {
                tx.send(late()).unwrap();
            }
            let (line, warnings) = wait(rx, deadline);
            assert_eq!(warnings, [STOPPED]);
            assert_eq!(
                line.unwrap().unwrap(),
                r#"{"additional_context":"veryn. (advisory, not a review): Unknown, time budget"}"#
            );
            assert!(tx.send(late()).is_err());
        }
    }
}
