use crate::summary::{error_path, print_error};
use std::{ffi::OsString, fs, io::Write, path::Path, process::ExitCode};
use veryn_render::{
    view3d,
    whyflow::{html, svg},
};

pub const USAGE: &str = "usage: veryn view <after-report.json> [--before <before-report.json>] [--3d | --dossier] [--diff <diff.json>] --out <path.svg|path.html> (--3d and --dossier require .html)";

fn read<T>(path: &Path, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", error_path(path)))?;
    parse(&bytes).map_err(|e| format!("{}: {e}", error_path(path)))
}

fn write(
    after: &Path,
    before: Option<&Path>,
    out: &Path,
    three_d: bool,
    dossier: bool,
    diff: Option<&view3d::Diff>,
) -> Result<(), String> {
    let document = if three_d {
        let after = read(after, view3d::report)?;
        let before = before.map(|p| read(p, view3d::report)).transpose()?;
        view3d::html_with_diff(&after, before.as_ref(), diff)
    } else if let Some(base) = before.filter(|_| dossier) {
        let base = fs::read(base).map_err(|e| format!("{}: {e}", error_path(base)))?;
        read(after, |bytes| {
            veryn_render::map::comparison_with_diff(bytes, &base, diff)
        })?
    } else if before.is_none() && out.extension().is_some_and(|ext| ext == "html") {
        read(after, veryn_render::map::html)?
    } else {
        let after = read(after, svg)?;
        let before = before.map(|p| read(p, svg)).transpose()?;
        if out.extension().is_some_and(|ext| ext == "html") {
            html(&after, before.as_ref())
        } else {
            after.into_string()
        }
    };
    fs::File::create_new(out)
        .and_then(|mut file| file.write_all(document.as_bytes()))
        .map_err(|e| format!("{}: {e}", error_path(out)))
}

pub fn main(args: &[OsString]) -> ExitCode {
    let usage = || {
        eprintln!("{USAGE}");
        ExitCode::from(64)
    };
    let [after, rest @ ..] = args else {
        return usage();
    };
    let (mut before, mut out, mut diff) = (None, None, None);
    let (mut three_d, mut dossier) = (false, false);
    let mut args = rest.iter();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--3d") if !three_d && !dossier => three_d = true,
            Some("--dossier") if !dossier && !three_d => dossier = true,
            Some("--out") if out.is_none() => out = args.next().map(Path::new),
            Some("--diff") if diff.is_none() => {
                let Some(path) = args.next() else {
                    return usage();
                };
                diff = Some(Path::new(path));
            }
            Some("--before") if before.is_none() => {
                let Some(path) = args.next() else {
                    return usage();
                };
                before = Some(Path::new(path));
            }
            _ => return usage(),
        }
    }
    let Some(out) = out else { return usage() };
    match out.extension().and_then(|s| s.to_str()) {
        Some("svg") if !three_d && !dossier => (),
        Some("html") => (),
        _ => return usage(),
    };
    let diff = match diff {
        Some(_) if !(three_d || dossier && before.is_some()) => return usage(),
        Some(path) => match read(path, view3d::diff) {
            Ok(value) => Some(value),
            Err(e) => {
                print_error(e);
                return ExitCode::from(65);
            }
        },
        None => None,
    };
    match write(
        Path::new(after),
        before,
        out,
        three_d,
        dossier,
        diff.as_ref(),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            print_error(e);
            ExitCode::from(2)
        }
    }
}
