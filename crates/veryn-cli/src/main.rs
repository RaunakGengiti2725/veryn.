//! Offline, single-directory analysis. Only a complete report goes to stdout.

mod comment;
mod diff;
mod gcc;
mod hook;
mod init;
mod links;
mod project;
mod receipts;
mod recipe;
mod review;
mod sarif;
mod shadow;
mod stats;
mod statusline;
mod summary;
mod view;

#[cfg(test)]
#[path = "../tests/support/shared_fixture.rs"]
mod shared_fixture;

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::Path,
    process::ExitCode,
    str::FromStr,
    sync::Arc,
    thread,
};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::RepoPath,
};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

enum Format {
    Json { pretty: bool },
    Summary,
    Gcc,
    Sarif { pretty: bool },
}

struct Options<'a> {
    root: &'a Path,
    format: Format,
    coverage: bool,
    threads: Option<usize>,
    seed: Option<u64>,
    stats_out: Option<&'a Path>,
}

fn decimal<T: FromStr>(value: &OsStr) -> Option<T> {
    let text = value.to_str()?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse(args: &[OsString]) -> Option<Options<'_>> {
    let [command, root, flags @ ..] = args else {
        return None;
    };
    if command != "analyze" || root.is_empty() || root.as_encoded_bytes().starts_with(b"-") {
        return None;
    }
    let mut rest = flags;
    let mut coverage = rest.first().is_some_and(|arg| arg == "--coverage");
    if coverage {
        rest = &rest[1..];
    }
    let (format, options) = match rest {
        [] => {
            coverage = true;
            ("summary", rest)
        }
        [flag, rest @ ..] if flag == "--format" => {
            let (name, options) = rest.split_first()?;
            (name.to_str()?, options)
        }
        [flag, rest @ ..] if flag == "--format=gcc" => ("gcc", rest),
        [flag, rest @ ..] if flag == "--format=json" => ("json", rest),
        [flag, rest @ ..] if flag == "--format=sarif" => ("sarif", rest),
        _ => return None,
    };
    let (mut pretty, mut threads, mut seed) = (false, None, None);
    let mut stats_out = None;
    let mut rest = options.iter();
    while let Some(option) = rest.next() {
        match option.to_str()? {
            "--coverage" if !coverage => coverage = true,
            "--pretty" if !pretty => pretty = true,
            "--stats-out" if stats_out.is_none() => {
                let path = rest.next()?;
                if path.is_empty() || path.as_encoded_bytes().starts_with(b"-") {
                    return None;
                }
                stats_out = Some(Path::new(path));
            }
            "--threads" if threads.is_none() => {
                let n = decimal(rest.next()?)?;
                if !cold::Driver::supports_threads(n) {
                    return None;
                }
                threads = Some(n);
            }
            "--debug-shuffle-input" if seed.is_none() => seed = Some(decimal(rest.next()?)?),
            _ => return None,
        }
    }
    let format = match format {
        "json" => Format::Json { pretty },
        "summary" => Format::Summary,
        "gcc" if !pretty => Format::Gcc,
        "sarif" => Format::Sarif { pretty },
        _ => return None,
    };
    Some(Options {
        root: Path::new(root),
        format,
        coverage,
        threads,
        seed,
        stats_out,
    })
}

fn analyze(
    options: Options<'_>,
    observe: impl Fn(cold::Phase, &RepoPath) + Sync,
) -> Result<String, Box<dyn std::error::Error>> {
    let snapshot = capture::project(
        options.root,
        &RepoPath::new("policy.toml")?,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )?;
    let threads = match options.threads {
        Some(n) => n,
        None => thread::available_parallelism()?.get(),
    };
    let driver = cold::Driver::new(threads)?;
    let report = driver.analyze_project_observed(&snapshot, options.seed, observe)?;
    let document = if !options.coverage
        && report.legacy_output_eligible()
        && let Some(inner) = report.analysis()
    {
        match options.format {
            Format::Json { pretty: true } => to_pretty_document(inner),
            Format::Json { pretty: false } => to_compact_document(inner),
            Format::Summary => summary::render(inner),
            Format::Gcc => gcc::render(inner),
            Format::Sarif { pretty } => sarif::render(inner, pretty),
        }
    } else {
        match options.format {
            Format::Json { pretty: true } => to_pretty_document(&report),
            Format::Json { pretty: false } => to_compact_document(&report),
            Format::Summary => project::render(&report, false),
            Format::Gcc => project::render(&report, true),
            Format::Sarif { pretty } => sarif::render_project(&report, pretty),
        }
    };
    if let Some(path) = options.stats_out {
        std::fs::write(
            path,
            to_compact_document(&stats::from_report(&report, options.root)?),
        )?;
    }
    Ok(document)
}

fn write_report(options: Options<'_>) -> Result<(), Box<dyn std::error::Error>> {
    let document = analyze(options, |_, _| {})?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(document.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|command| command == "links") {
        return links::main(&args[1..]);
    }
    if args.first().is_some_and(|command| command == "diff") {
        return diff::main(&args[1..]);
    }
    if args.first().is_some_and(|command| command == "review") {
        return review::main(&args[1..]);
    }
    if args.first().is_some_and(|command| command == "view") {
        return view::main(&args[1..]);
    }
    if args.first().is_some_and(|command| command == "comment") {
        return comment::main(&args[1..]);
    }
    if matches!(
        args.first().and_then(|a| a.to_str()),
        Some("hook" | "hooks")
    ) {
        return hook::run(&args);
    }
    if args.first().is_some_and(|c| c == "init") {
        return init::main(&args[1..]);
    }
    if matches!(
        args.first().and_then(|arg| arg.to_str()),
        Some("receipts" | "explain" | "witness")
    ) {
        return receipts::main(&args);
    }
    if args.first().is_some_and(|c| c == "statusline") {
        return statusline::main(&args[1..]);
    }
    if args.first().is_some_and(|c| c == "shadow") {
        return shadow::main(&args[1..]);
    }
    let Some(options) = parse(&args) else {
        eprintln!(
            "usage: veryn analyze <dir> [--coverage] [--format <json|summary|gcc|sarif> [--pretty] [--threads <n>] [--stats-out <path>]]"
        );
        eprintln!("{}", diff::USAGE);
        eprintln!("{}", review::USAGE);
        eprintln!("{}", view::USAGE);
        eprintln!("{}", comment::USAGE);
        eprintln!("{}", init::USAGE);
        eprintln!("{}", links::USAGE);
        eprintln!("{}", receipts::USAGE);
        eprintln!("{}", statusline::USAGE);
        eprintln!("{}", shadow::USAGE);
        return ExitCode::from(64);
    };
    match write_report(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("veryn: {error}");
            ExitCode::FAILURE
        }
    }
}

#[test]
fn parsed_options_reach_the_pool_and_both_shuffles() {
    use cold::Phase;
    use std::sync::Mutex;
    const ROOT: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/ts/cp01_workspace_family"
    );
    const A: &str = "src/auth.ts";
    const D: &str = "src/db.ts";
    const W: &str = "src/workspace.ts";

    let default_width = thread::available_parallelism().unwrap().get();
    let mut reference = None;
    for (flags, width, work, merge) in [
        (&[][..], default_width, [A, D, W], [A, D, W]),
        (
            &["--threads", "1", "--debug-shuffle-input", "0"],
            1,
            [W, A, D],
            [D, W, A],
        ),
        (
            &["--debug-shuffle-input", "7", "--threads", "8"],
            8,
            [D, W, A],
            [A, W, D],
        ),
    ] {
        let args: Vec<OsString> = ["analyze", ROOT, "--format", "json"]
            .iter()
            .chain(flags)
            .map(OsString::from)
            .collect();
        let log = Mutex::new(Vec::new());
        let document = analyze(parse(&args).unwrap(), |phase, path| {
            log.lock().unwrap().push((phase, path.clone()));
        })
        .unwrap();
        assert!(!document.is_empty());
        assert_eq!(reference.get_or_insert_with(|| document.clone()), &document);

        let (mut schedule, mut starts, mut merged) = (Vec::new(), Vec::new(), Vec::new());
        let events = log.into_inner().unwrap();
        for (phase, path) in &events {
            match *phase {
                Phase::Scheduled => schedule.push(path.as_str()),
                Phase::Started {
                    width: actual,
                    worker,
                } => {
                    assert_eq!(actual, width);
                    assert!(worker.unwrap() < width);
                    starts.push(path.as_str());
                }
                Phase::Classifying { worker } => assert!(worker.unwrap() < width),
                Phase::Merging => merged.push(path.as_str()),
            }
        }
        assert_eq!(schedule, work);
        if width == 1 {
            assert_eq!(starts, work);
        }
        starts.sort_unstable();
        assert_eq!(starts, [A, D, W]);
        assert_eq!(merged, merge);
    }
}
