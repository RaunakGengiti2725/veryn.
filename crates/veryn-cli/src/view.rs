use std::{ffi::OsString, fs, io::Write, path::Path, process::ExitCode};
use veryn_render::whyflow::{Svg, html, svg};

pub const USAGE: &str = "usage: veryn view <after-report.json> [--before <before-report.json>] --out <path.svg|path.html>";

fn read(path: &Path) -> Result<Svg, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    svg(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(after: &Path, before: Option<&Path>, out: &Path, page: bool) -> Result<(), String> {
    let after = read(after)?;
    let before = before.map(read).transpose()?;
    let document = if page {
        html(&after, before.as_ref())
    } else {
        after.into_string()
    };
    fs::File::create_new(out)
        .and_then(|mut file| file.write_all(document.as_bytes()))
        .map_err(|e| format!("{}: {e}", out.display()))
}

pub fn main(args: &[OsString]) -> ExitCode {
    let usage = || {
        eprintln!("{USAGE}");
        ExitCode::from(64)
    };
    let [after, rest @ ..] = args else {
        return usage();
    };
    let (mut before, mut out) = (None, None);
    for pair in rest.chunks(2) {
        match pair {
            [flag, path] if flag == "--out" && out.is_none() => out = Some(Path::new(path)),
            [flag, path] if flag == "--before" && before.is_none() => {
                before = Some(Path::new(path))
            }
            _ => return usage(),
        }
    }
    let Some(out) = out else { return usage() };
    let page = match out.extension().and_then(|s| s.to_str()) {
        Some("svg") => false,
        Some("html") => true,
        _ => return usage(),
    };
    match write(Path::new(after), before, out, page) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("veryn: {e}");
            ExitCode::from(2)
        }
    }
}
