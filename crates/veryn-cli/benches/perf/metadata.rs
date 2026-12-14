use serde::Serialize;
use std::{env::consts, fs, path::Path, process::Command, thread};

pub const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn output(command: &mut Command) -> Option<String> {
    let result = command.output().ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

pub fn commit() -> Option<String> {
    let git = |args: &[&str]| output(Command::new("git").args(["-C", ROOT]).args(args));
    let mut hash = git(&["rev-parse", "HEAD"])?;
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !git(&["status", "--porcelain"])?.is_empty() {
        hash.push_str("+dirty");
    }
    Some(hash)
}

pub fn utc(seconds: u64) -> String {
    let mut days = seconds / 86400;
    let mut year = 1970u64;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let length = 365 + u64::from(leap(year));
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let mut month = 1;
    for length in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[derive(Serialize)]
pub struct Machine {
    os: &'static str,
    arch: &'static str,
    logical_cpus: Option<usize>,
    load_average: Option<f64>,
}

pub fn machine() -> Machine {
    let load = match consts::OS {
        "macos" => output(Command::new("/usr/sbin/sysctl").args(["-n", "vm.loadavg"])),
        "linux" => fs::read_to_string(Path::new("/proc/loadavg")).ok(),
        _ => None,
    };
    Machine {
        os: consts::OS,
        arch: consts::ARCH,
        logical_cpus: thread::available_parallelism().ok().map(usize::from),
        load_average: load.and_then(|s| {
            s.trim_start_matches('{')
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        }),
    }
}
