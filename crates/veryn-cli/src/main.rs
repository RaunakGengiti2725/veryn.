//! Offline, single-directory analysis. Only a complete report goes to stdout.

mod arguments;
mod check;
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

fn parse(args: &[OsString]) -> Result<Options<'_>, String> {
    let mut rest = args[1..].iter();
    let root = arguments::directory(rest.next(), "<dir>")?;
    let mut coverage = false;
    let mut format = None;
    let (mut pretty, mut threads, mut seed) = (false, None, None);
    let mut stats_out = None;
    while let Some(option) = rest.next() {
        let flag = option
            .to_str()
            .ok_or_else(|| arguments::unexpected(option))?;
        match flag {
            "--coverage" if !coverage => coverage = true,
            "--coverage" => return Err("--coverage is given twice".into()),
            _ if flag == "--format" || flag.starts_with("--format=") => {
                if format.is_some() {
                    return Err("--format is given twice".into());
                }
                format = Some(arguments::format_name(
                    option,
                    &mut rest,
                    &["json", "summary", "gcc", "sarif"],
                )?);
            }
            "--pretty" | "--threads" | "--stats-out" if format.is_none() => {
                return Err(format!("{flag} must come after --format"));
            }
            "--pretty" if !pretty => pretty = true,
            "--stats-out" if stats_out.is_none() => {
                stats_out = Some(arguments::filename(flag, rest.next())?);
            }
            "--threads" if threads.is_none() => {
                threads = Some(arguments::threads(rest.next())?);
            }
            "--debug-shuffle-input" if format.is_none() => {
                return Err("the seed must come after --format".into());
            }
            "--debug-shuffle-input" if seed.is_none() => {
                let value = rest.next().ok_or("missing seed")?;
                seed = Some(decimal(value).ok_or_else(|| {
                    format!(
                        "expected an unsigned 64-bit seed, not {}",
                        arguments::quoted(value)
                    )
                })?);
            }
            "--debug-shuffle-input" => return Err("the seed is given twice".into()),
            _ if flag.starts_with("--debug-shuffle-input=") => {
                return Err("the seed must be a separate argument".into());
            }
            "--pretty" | "--stats-out" | "--threads" => {
                return Err(format!("{flag} is given twice"));
            }
            _ => return Err(arguments::unexpected(option)),
        }
    }
    coverage |= format.is_none();
    let format = match format.unwrap_or("summary") {
        "json" => Format::Json { pretty },
        "summary" => Format::Summary,
        "gcc" if !pretty => Format::Gcc,
        "sarif" => Format::Sarif { pretty },
        "gcc" => return Err("--pretty does not work with --format gcc".into()),
        _ => unreachable!("format was validated above"),
    };
    Ok(Options {
        root,
        format,
        coverage,
        threads,
        seed,
        stats_out,
    })
}

fn capture_error(error: capture::CaptureError, root: &Path, policy: &Path) -> String {
    use capture::{CaptureError, PolicyError};
    let root = summary::error_path(root);
    match error {
        CaptureError::Policy(PolicyError::Symlink { .. }) => {
            format!("{}: is a symlink", summary::error_path(policy))
        }
        CaptureError::Policy(reason) => format!(
            "{}: {}",
            summary::error_path(policy),
            summary::escape(&reason.to_string())
        ),
        CaptureError::Root(io::ErrorKind::NotFound) => {
            format!("{root}: no such directory")
        }
        CaptureError::Root(kind) => format!("{root}: {kind}"),
        CaptureError::RootNotDirectory => format!("{root}: not a directory"),
        // The capture error itself can include a nested repository path.
        other => format!("{root}: {}", summary::escape(&other.to_string())),
    }
}

fn analysis_error(error: cold::Error, policy: &Path) -> String {
    match error {
        cold::Error::Policy(reason) => format!("{}: {reason}", summary::error_path(policy)),
        other => summary::escape(&other.to_string()),
    }
}

fn analyze(
    options: Options<'_>,
    observe: impl Fn(cold::Phase, &RepoPath) + Sync,
) -> Result<String, Box<dyn std::error::Error>> {
    let snapshot = capture::project(
        options.root,
        &RepoPath::new("policy.toml")?,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .map_err(|e| match e {
        // Analyze and the daemon expose the same root error. Other commands
        // retain their path-bearing diagnostics through capture_error.
        capture::CaptureError::Root(_) | capture::CaptureError::RootNotDirectory => e.to_string(),
        capture::CaptureError::Policy(capture::PolicyError::Symlink { .. }) => {
            summary::escape(&e.to_string())
        }
        other => capture_error(other, options.root, Path::new("policy.toml")),
    })?;
    let threads = match options.threads {
        Some(n) => n,
        None => thread::available_parallelism()?.get(),
    };
    let driver = cold::Driver::new(threads)?;
    let report = driver
        .analyze_project_observed(&snapshot, options.seed, observe)
        .map_err(|e| match e {
            cold::Error::Policy(_) => e.to_string(),
            other => summary::escape(&other.to_string()),
        })?;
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
        )
        .map_err(|e| format!("{}: {e}", summary::error_path(path)))?;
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

const USAGE: &[&str] = &[
    "usage: veryn analyze <dir> [--coverage] [--format <json|summary|gcc|sarif> [--pretty] [--threads <n>] [--stats-out <path>]]",
    check::USAGE,
    diff::USAGE,
    review::USAGE,
    view::USAGE,
    comment::USAGE,
    init::USAGE,
    links::USAGE,
    receipts::USAGE,
    statusline::USAGE,
    shadow::USAGE,
    hook::USAGE,
];

fn usage_error(command: Option<&OsString>) -> ExitCode {
    eprintln!("{}", USAGE.join("\n"));
    if let Some(command) = command
        && !matches!(
            command.to_str(),
            Some("--version" | "-V" | "--help" | "-h" | "help")
        )
    {
        summary::print_error(format_args!(
            "unknown command {}",
            arguments::quoted(command)
        ));
    }
    ExitCode::from(64)
}

fn print_info(text: &str) -> ExitCode {
    let mut stdout = io::stdout().lock();
    let result = writeln!(stdout, "{text}").and_then(|()| stdout.flush());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            summary::print_error(error);
            ExitCode::FAILURE
        }
    }
}

const SHORT_HELP: &str = "veryn. Review your changes locally.

  veryn          Check changes and save a map
  veryn open     Open the last map
  veryn why      Check again and explain the result
  veryn --agent  Print a short review for an agent
  veryn --json   Print the full result as JSON
  veryn setup    Set up hooks for this project";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [arg] if arg == "--version" || arg == "-V" => {
            return print_info(concat!("veryn ", env!("CARGO_PKG_VERSION")));
        }
        [] => return check::simple::review(false),
        [arg] if arg == "open" => return check::simple::open(),
        [arg] if arg == "why" => return check::simple::review(true),
        [arg] if arg == "--agent" => return check::alias(true),
        [arg] if arg == "--json" => return check::alias(false),
        [arg] if arg == "setup" => return hook::setup(),
        [arg] if arg == "--help" || arg == "-h" || arg == "help" => return print_info(SHORT_HELP),
        [cmd, scope] if cmd == "help" && scope == "all" => return print_info(&USAGE.join("\n")),
        [command, flag] if flag == "--help" || flag == "-h" => {
            for line in USAGE.iter().flat_map(|usage| usage.lines()) {
                // The second hook synopsis is indented under the first.
                if let Some((_, syntax)) = line.split_once("veryn ")
                    && syntax
                        .split_whitespace()
                        .next()
                        .is_some_and(|name| command == name)
                {
                    return print_info(&format!("usage: veryn {syntax}"));
                }
            }
            return usage_error(Some(command));
        }
        _ => {}
    }
    dispatch(&args)
}

fn dispatch(args: &[OsString]) -> ExitCode {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("links") => links::main(&args[1..]),
        Some("check") => check::main(&args[1..]),
        Some("diff") => diff::main(&args[1..]),
        Some("review") => review::main(&args[1..]),
        Some("view") => view::main(&args[1..]),
        Some("comment") => comment::main(&args[1..]),
        Some("hook" | "hooks") => hook::run(args),
        Some("init") => init::main(&args[1..]),
        Some("receipts" | "explain" | "witness") => receipts::main(args),
        Some("statusline") => statusline::main(&args[1..]),
        Some("shadow") => shadow::main(&args[1..]),
        Some("analyze") => run_analyze(args),
        _ => usage_error(args.first()),
    }
}

fn run_analyze(args: &[OsString]) -> ExitCode {
    let options = match parse(args) {
        Ok(options) => options,
        Err(reason) => {
            eprintln!("{}", USAGE[0]);
            summary::print_error(reason);
            return ExitCode::from(64);
        }
    };
    match write_report(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            summary::print_error(error);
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
