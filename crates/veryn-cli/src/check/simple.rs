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

fn compare(explain: bool) -> Result<ExitCode> {
    let (_scratch, child) = worker(&["--json".into()], true)?;
    let Some(code @ (0 | 3 | 4)) = child.status.code() else {
        return Err(
            "could not read the project or its history. Run veryn check for details.".into(),
        );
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
