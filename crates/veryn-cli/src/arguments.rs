use crate::{decimal, summary::escape};
use std::{
    ffi::{OsStr, OsString},
    path::Path,
};
use veryn_verify::cold::Driver;

pub fn quoted(arg: &OsStr) -> String {
    format!("'{}'", escape(&arg.to_string_lossy()))
}

pub fn unexpected(arg: &OsStr) -> String {
    if arg.as_encoded_bytes().starts_with(b"-") {
        format!("unknown option {}", quoted(arg))
    } else {
        format!("unexpected argument {}", quoted(arg))
    }
}

pub fn directory<'a>(value: Option<&'a OsString>, name: &str) -> Result<&'a Path, String> {
    match value {
        Some(arg) if arg.as_encoded_bytes().starts_with(b"-") => {
            Err(format!("expected {name}, not {}", quoted(arg)))
        }
        Some(arg) if !arg.is_empty() => Ok(Path::new(arg)),
        _ => Err(format!("missing {name}")),
    }
}

pub fn filename<'a>(flag: &str, value: Option<&'a OsString>) -> Result<&'a Path, String> {
    match value {
        Some(arg) if !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-") => {
            Ok(Path::new(arg))
        }
        Some(arg) => Err(format!("{flag} needs a file name, not {}", quoted(arg))),
        None => Err(format!("{flag} needs a file name")),
    }
}

pub fn threads(value: Option<&OsString>) -> Result<usize, String> {
    let reason = "--threads needs a supported positive whole number";
    let arg = value.ok_or(reason)?;
    decimal(arg)
        .filter(|&n| Driver::supports_threads(n))
        .ok_or_else(|| format!("{reason}, not {}", quoted(arg)))
}

pub fn format_name<'a>(
    flag: &'a OsString,
    rest: &mut std::slice::Iter<'a, OsString>,
    choices: &[&str],
) -> Result<&'a str, String> {
    let expected = || format!("--format needs one of {}", choices.join(", "));
    let (value, name) = if flag == "--format" {
        let arg = rest.next().ok_or_else(expected)?;
        (arg, arg.to_str())
    } else {
        (
            flag,
            flag.to_str().and_then(|s| s.strip_prefix("--format=")),
        )
    };
    name.filter(|name| choices.contains(name))
        .ok_or_else(|| format!("{}, not {}", expected(), quoted(value)))
}
