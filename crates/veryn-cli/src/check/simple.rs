//! The short commands consume the same isolated comparison as the full CLI.
mod map;
mod receipt;

use super::{Result, exit_code, report, worker};
use serde_json::Value;
use std::process::ExitCode;

pub(crate) fn open() -> ExitCode {
    match map::open() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            crate::summary::print_error(reason);
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn review(explain: bool) -> ExitCode {
    match compare(explain) {
        Ok(code) => code,
        Err(reason) => {
            crate::summary::print_error(reason);
            ExitCode::FAILURE
        }
    }
}

/// Why was nothing compared? The worker says it in one line.
fn refusal(errors: &[u8]) -> String {
    let errors = String::from_utf8_lossy(errors);
    let reason = errors
        .lines()
        .find_map(|line| line.strip_prefix("veryn check: "));
    reason
        .unwrap_or("could not read the project or its history. Run veryn check for details.")
        .to_owned()
}

#[test]
fn a_refusal_is_one_line_with_the_reason() {
    let general = refusal(b"");
    assert!(general.contains("veryn check") && !general.contains('\n'));
    assert_eq!(refusal(b"killed\n"), general);
    // The time of each phase can stand in front of it.
    let errors = b"veryn check git: 12 us\nveryn check: no commit yet\nmore\n";
    assert_eq!(refusal(errors), "no commit yet");
}

fn compare(explain: bool) -> Result<ExitCode> {
    let (_scratch, child) = worker(&["--json".into()], true)?;
    let Some(code @ (0 | 3 | 4)) = child.status.code() else {
        return Err(refusal(&child.stderr));
    };
    let doc: Value =
        serde_json::from_slice(&child.stdout).map_err(|_| "could not read the check result")?;
    if i32::from(exit_code(&doc)) != code {
        return Err("the check did not finish".into());
    }
    let text = if explain {
        receipt::why(&doc)
    } else {
        let map = map::save(&doc, &child.stdout);
        receipt::render(&doc, map)
    };
    let printed = crate::print_info(&text);
    if printed != ExitCode::SUCCESS {
        return Ok(printed);
    }
    Ok(ExitCode::from(code as u8))
}
