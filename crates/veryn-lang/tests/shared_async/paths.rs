use super::interpreter::{Action, enumerate};
use std::collections::BTreeSet;
use veryn_core::ir::*;

pub type Paths = BTreeSet<String>;

fn event(op: &Instr) -> Option<(&str, String)> {
    match op {
        Instr::Call {
            callee: Callee::Opaque { name, .. },
            ..
        } => Some(("call ", name.to_string())),
        Instr::Await { .. } => Some(("", "await".into())),
        Instr::Unsupported {
            reason,
            dst,
            operands,
        } => {
            let label = match (reason, dst, operands.as_slice()) {
                (UnsupportedReason::ExceptionHandling, Some(_), []) => "exc",
                (UnsupportedReason::ExceptionHandling, Some(_), [_]) => "test",
                (UnsupportedReason::ControlFlow, Some(_), [_]) => "step",
                (UnsupportedReason::ControlFlow, None, [_]) => "close",
                (UnsupportedReason::Expression, Some(_), [_]) => "value",
                _ => panic!("{op:?}"),
            };
            Some(("", label.into()))
        }
        // The opaque type token of a typed handler whose type is not a
        // local is infallible and records no event, like a copy.
        Instr::Assign { .. }
        | Instr::Alloc {
            kind: AllocKind::Object,
            ..
        } => None,
        _ => panic!("{op:?}"),
    }
}

// Keep explicit paths separate so an implicit exit cannot mask a lost mark.
#[derive(Default, Debug)]
pub struct Trace {
    pub explicit: Paths,
    pub implicit: Paths,
}
impl Trace {
    pub fn all(&self) -> Paths {
        self.explicit.union(&self.implicit).cloned().collect()
    }
}
pub fn trace(ir: &FunctionIr) -> Trace {
    let mut result = Trace::default();
    for path in enumerate(ir) {
        let mut events = Vec::<String>::new();
        for (step, &block) in path.blocks.iter().enumerate() {
            let b = ir.block(block).unwrap();
            for (i, op) in b.instrs().iter().enumerate() {
                let failed = path.failures.contains(&(step, i as u32));
                let Some((prefix, name)) = event(op) else {
                    assert!(!failed && !op.fallible());
                    continue;
                };
                assert!(op.fallible());
                // The iterator test and value extraction represent one step.
                let value = name == "value";
                if value {
                    assert_eq!(events.pop().as_deref(), Some("step"));
                }
                let label = if value { "step" } else { &name };
                if failed {
                    assert!(b.completes(i));
                    events.push(format!("fail {label}"));
                    break;
                }
                if !b.completes(i) {
                    let mut exit = events.clone();
                    exit.push(format!("fail {label}"));
                    exit.push("exit throw".into());
                    result.implicit.insert(exit.join(", "));
                }
                events.push(format!("{prefix}{label}"));
            }
            for e in path.events.iter().filter(|e| e.step == step) {
                let verb = match e.action {
                    Action::Enter => "enter",
                    Action::Resume => "resume",
                };
                events.push(format!("{verb} {}", e.kind));
            }
            match b.terminator() {
                Terminator::Return(_) => events.push("exit return".into()),
                Terminator::Throw(_) => events.push("exit throw".into()),
                Terminator::Unknown(_) => panic!("unexpected unknown exit"),
                _ => {}
            }
        }
        result.explicit.insert(events.join(", "));
    }
    result
}
