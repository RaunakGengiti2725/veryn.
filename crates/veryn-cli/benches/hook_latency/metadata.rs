use serde::Serialize;
use std::{fs, process::Command};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
pub fn commit() -> Option<String> {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-C", ROOT])
            .args(args)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    };
    let mut head = String::from_utf8(git(&["rev-parse", "HEAD"])?)
        .ok()?
        .trim()
        .to_owned();
    if head.len() != 40 || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !git(&["status", "--porcelain"])?.is_empty() {
        head.push_str("+dirty");
    }
    Some(head)
}

pub fn rfc3339(seconds: u64) -> String {
    // March-based Gregorian eras keep leap days at the end of the year.
    let days = seconds / 86400 + 719468;
    let era = days / 146097;
    let day = days % 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let m = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * m + 2) / 5 + 1;
    let month = (m + 2) % 12 + 1;
    let y = year + 400 * era + u64::from(month <= 2);
    format!(
        "{y:04}-{month:02}-{d:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn load_average() -> Option<f64> {
    let text = match std::env::consts::OS {
        "linux" => fs::read_to_string("/proc/loadavg").ok()?,
        "macos" => {
            let out = Command::new("/usr/sbin/sysctl")
                .args(["-n", "vm.loadavg"])
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8(out.stdout).ok()?
        }
        _ => return None,
    };
    text.trim_start_matches('{')
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[derive(Serialize)]
pub struct Machine {
    pub os: &'static str,
    pub arch: &'static str,
    pub logical_cpus: Option<usize>,
    pub load_average: Option<f64>,
}
