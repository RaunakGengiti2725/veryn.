use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use veryn_core::evidence::EvidenceClass;

pub const Z_95: f64 = 1.96;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedVerdict {
    EstablishedUnderModel,
    StaticCandidate,
    Unknown,
}

impl ExpectedVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EstablishedUnderModel => "EstablishedUnderModel",
            Self::StaticCandidate => "StaticCandidate",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservedOutcome {
    Reported {
        verdict: EvidenceClass,
        causes: Vec<String>,
    },
    Unsupported,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreRow {
    pub lane: String,
    pub scenario: String,
    pub expected: ExpectedVerdict,
    pub observed: ObservedOutcome,
    pub conformance_state: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct S1Lane {
    pub lane: String,
    pub n: usize,
    pub n_expected_static_candidate: usize,
    pub n_expected_unknown: usize,
    pub false_passes: Option<usize>,
    pub rate: Option<f64>,
    pub wilson_low: Option<f64>,
    pub wilson_high: Option<f64>,
    pub credible_n: usize,
    pub families: usize,
    pub credible_rate: Option<f64>,
    pub credible_wilson_low: Option<f64>,
    pub credible_wilson_high: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct S2Lane {
    pub lane: String,
    pub ran: usize,
    pub not_run: usize,
    pub established: usize,
    pub static_candidate: usize,
    pub unknown: usize,
    pub unsupported: usize,
    pub unknown_rate: Option<f64>,
    pub wilson_low: Option<f64>,
    pub wilson_high: Option<f64>,
    pub silent_unknowns: usize,
    pub uncaused_unknowns: usize,
    pub causes: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreSummary {
    pub s1: Vec<S1Lane>,
    pub s2: Vec<S2Lane>,
    pub total_false_passes: usize,
    pub total_unscored: usize,
    pub total_uncaused_unknowns: usize,
    pub offending: Vec<String>,
    pub exit_code: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MachineInfo {
    pub os: &'static str,
    pub arch: &'static str,
    pub logical_cpus: Option<usize>,
    pub load_average: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunMeta {
    pub veryn_version: String,
    pub commit: Option<String>,
    pub date: String,
    pub machine: MachineInfo,
    pub corpus: String,
    pub lanes: usize,
    pub scenarios: usize,
    pub matrix_blake3: String,
    pub z: f64,
    pub raw: Option<String>,
}

enum Classified {
    EstablishedUnderModel,
    StaticCandidate,
    Unknown,
    Unscored(EvidenceClass),
}

fn classify(verdict: EvidenceClass) -> Classified {
    match verdict {
        EvidenceClass::EstablishedUnderModel => Classified::EstablishedUnderModel,
        EvidenceClass::StaticCandidate => Classified::StaticCandidate,
        EvidenceClass::Unknown => Classified::Unknown,
        EvidenceClass::ReproducedRegression
        | EvidenceClass::ReproducedViolation
        | EvidenceClass::BoundedCheckCompleted
        | EvidenceClass::ConventionDeviation
        | EvidenceClass::Conflict => Classified::Unscored(verdict),
    }
}

pub fn is_false_pass(expected: ExpectedVerdict, observed: &ObservedOutcome) -> bool {
    match observed {
        ObservedOutcome::Reported { verdict, .. } => {
            matches!(classify(*verdict), Classified::EstablishedUnderModel)
                && matches!(
                    expected,
                    ExpectedVerdict::StaticCandidate | ExpectedVerdict::Unknown
                )
        }
        ObservedOutcome::Unsupported | ObservedOutcome::NotRun => false,
    }
}

pub fn wilson(k: usize, n: usize, z: f64) -> Option<(f64, f64)> {
    if n == 0 {
        return None;
    }
    let nf = n as f64;
    let p = (k as f64) / nf;
    let z2 = z * z;
    let denom = 1.0 + z2 / nf;
    let center = (p + z2 / (2.0 * nf)) / denom;
    let half = z * (p * (1.0 - p) / nf + z2 / (4.0 * nf * nf)).sqrt() / denom;
    let low = (center - half).max(0.0);
    let high = (center + half).min(1.0);
    Some((low, high))
}

#[derive(Default)]
struct LaneAcc {
    credible_n: usize,
    families: BTreeSet<String>,
    n_expected_static_candidate: usize,
    n_expected_unknown: usize,
    false_passes: usize,
    ran: usize,
    not_run: usize,
    established: usize,
    static_candidate: usize,
    unknown: usize,
    unsupported: usize,
    silent_unknowns: usize,
    uncaused_unknowns: usize,
    unscored: usize,
    causes: BTreeMap<String, usize>,
}

impl LaneAcc {
    fn to_s1(&self, lane: String, z: f64) -> S1Lane {
        let n = self.n_expected_static_candidate + self.n_expected_unknown;
        let raw = wilson(self.false_passes, n, z);
        // Lanes share cases, so the pooled count is not a sample of independent trials.
        let credible = if lane == "all" {
            None
        } else {
            wilson(self.false_passes, self.credible_n, z)
        };
        S1Lane {
            lane,
            n,
            n_expected_static_candidate: self.n_expected_static_candidate,
            n_expected_unknown: self.n_expected_unknown,
            false_passes: (n > 0).then_some(self.false_passes),
            rate: raw.map(|_| self.false_passes as f64 / n as f64),
            wilson_low: raw.map(|v| v.0),
            wilson_high: raw.map(|v| v.1),
            credible_n: self.credible_n,
            families: self.families.len(),
            credible_rate: credible.map(|_| self.false_passes as f64 / self.credible_n as f64),
            credible_wilson_low: credible.map(|v| v.0),
            credible_wilson_high: credible.map(|v| v.1),
        }
    }

    fn to_s2(&self, lane: String, z: f64) -> S2Lane {
        let (unknown_rate, wilson_low, wilson_high) = if self.ran == 0 {
            (None, None, None)
        } else {
            let num = self.unknown + self.unsupported;
            let rate = (num as f64) / (self.ran as f64);
            let (low, high) = wilson(num, self.ran, z).expect("ran > 0");
            (Some(rate), Some(low), Some(high))
        };
        S2Lane {
            lane,
            ran: self.ran,
            not_run: self.not_run,
            established: self.established,
            static_candidate: self.static_candidate,
            unknown: self.unknown,
            unsupported: self.unsupported,
            unknown_rate,
            wilson_low,
            wilson_high,
            silent_unknowns: self.silent_unknowns,
            uncaused_unknowns: self.uncaused_unknowns,
            causes: self.causes.clone(),
        }
    }

    fn merge_into(&self, dst: &mut Self) {
        dst.credible_n += self.credible_n;
        dst.families.extend(self.families.iter().cloned());
        dst.n_expected_static_candidate += self.n_expected_static_candidate;
        dst.n_expected_unknown += self.n_expected_unknown;
        dst.false_passes += self.false_passes;
        dst.ran += self.ran;
        dst.not_run += self.not_run;
        dst.established += self.established;
        dst.static_candidate += self.static_candidate;
        dst.unknown += self.unknown;
        dst.unsupported += self.unsupported;
        dst.silent_unknowns += self.silent_unknowns;
        dst.uncaused_unknowns += self.uncaused_unknowns;
        dst.unscored += self.unscored;
        for (cause, &count) in &self.causes {
            *dst.causes.entry(cause.clone()).or_insert(0) += count;
        }
    }
}

pub fn credible_negatives(
    rows: &[ScoreRow],
    controls: &BTreeMap<String, Vec<String>>,
) -> BTreeSet<(String, String)> {
    let mut expected = BTreeMap::new();
    let mut established = BTreeSet::new();
    for row in rows {
        expected.insert(&row.scenario, row.expected);
        if matches!(
            row.observed,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                ..
            }
        ) && row.conformance_state == "Passed"
        {
            established.insert((&row.lane, &row.scenario));
        }
    }
    let mut credible = BTreeSet::new();
    for row in rows {
        if row.expected == ExpectedVerdict::EstablishedUnderModel
            || row.observed == ObservedOutcome::NotRun
        {
            continue;
        }
        let mut has_positive = false;
        let paired = controls.get(&row.scenario).is_some_and(|ids| {
            ids.iter().all(|id| match expected.get(id) {
                None => false,
                Some(ExpectedVerdict::EstablishedUnderModel) => {
                    has_positive = true;
                    established.contains(&(&row.lane, id))
                }
                Some(_) => true,
            })
        });
        if is_false_pass(row.expected, &row.observed) || (paired && has_positive) {
            credible.insert((row.lane.clone(), row.scenario.clone()));
        }
    }
    credible
}

fn family(id: &str) -> &str {
    match id.rsplit_once("_c") {
        Some((base, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => id,
    }
}

#[allow(dead_code)] // Unpaired callers retain the original scoring interface.
pub fn score_rows(lanes_order: &[String], rows: &[ScoreRow], z: f64) -> ScoreSummary {
    score_rows_paired(lanes_order, rows, &BTreeMap::new(), z)
}

pub fn score_rows_paired(
    lanes_order: &[String],
    rows: &[ScoreRow],
    controls: &BTreeMap<String, Vec<String>>,
    z: f64,
) -> ScoreSummary {
    let mut by_lane: BTreeMap<&str, LaneAcc> = BTreeMap::new();
    for lane in lanes_order {
        by_lane.entry(lane.as_str()).or_default();
    }

    let credible = credible_negatives(rows, controls);
    for (lane, scenario) in &credible {
        let acc = by_lane.entry(lane).or_default();
        acc.credible_n += 1;
        acc.families.insert(family(scenario).to_owned());
    }
    let mut offending = Vec::new();
    for row in rows {
        let acc = by_lane.entry(row.lane.as_str()).or_default();
        match &row.observed {
            ObservedOutcome::NotRun => {
                acc.not_run += 1;
            }
            ObservedOutcome::Unsupported => {
                acc.ran += 1;
                acc.unsupported += 1;
                match row.expected {
                    ExpectedVerdict::EstablishedUnderModel => {}
                    ExpectedVerdict::StaticCandidate => acc.n_expected_static_candidate += 1,
                    ExpectedVerdict::Unknown => acc.n_expected_unknown += 1,
                }
            }
            ObservedOutcome::Reported { verdict, causes } => {
                acc.ran += 1;
                match row.expected {
                    ExpectedVerdict::EstablishedUnderModel => {}
                    ExpectedVerdict::StaticCandidate => acc.n_expected_static_candidate += 1,
                    ExpectedVerdict::Unknown => acc.n_expected_unknown += 1,
                }
                match classify(*verdict) {
                    Classified::EstablishedUnderModel => {
                        acc.established += 1;
                        if is_false_pass(row.expected, &row.observed) {
                            acc.false_passes += 1;
                            offending.push(format!(
                                "false_pass\t{}\t{}\texpected={}\tobserved=EstablishedUnderModel",
                                row.lane,
                                row.scenario,
                                row.expected.as_str()
                            ));
                        }
                    }
                    Classified::StaticCandidate => {
                        acc.static_candidate += 1;
                        if row.expected == ExpectedVerdict::Unknown {
                            acc.silent_unknowns += 1;
                        }
                    }
                    Classified::Unknown => {
                        acc.unknown += 1;
                        if causes.is_empty() {
                            acc.uncaused_unknowns += 1;
                            offending.push(format!(
                                "uncaused_unknown\t{}\t{}\texpected={}\tobserved=Unknown",
                                row.lane,
                                row.scenario,
                                row.expected.as_str()
                            ));
                        } else {
                            for cause in causes {
                                *acc.causes.entry(cause.clone()).or_insert(0) += 1;
                            }
                        }
                    }
                    Classified::Unscored(class) => {
                        acc.unscored += 1;
                        offending.push(format!(
                            "unscored\t{}\t{}\texpected={}\tobserved={}",
                            row.lane,
                            row.scenario,
                            row.expected.as_str(),
                            class.as_str()
                        ));
                    }
                }
            }
        }
    }

    let mut ordered_lanes: Vec<String> = lanes_order.to_vec();
    for &lane in by_lane.keys() {
        if !ordered_lanes.iter().any(|l| l == lane) {
            ordered_lanes.push(lane.to_owned());
        }
    }

    let mut total = LaneAcc::default();
    let mut s1 = Vec::with_capacity(ordered_lanes.len() + 1);
    let mut s2 = Vec::with_capacity(ordered_lanes.len() + 1);
    for lane in ordered_lanes {
        let acc = by_lane.get(lane.as_str()).expect("lane entry");
        acc.merge_into(&mut total);
        s1.push(acc.to_s1(lane.clone(), z));
        s2.push(acc.to_s2(lane, z));
    }
    s1.push(total.to_s1("all".to_owned(), z));
    s2.push(total.to_s2("all".to_owned(), z));

    let exit_code = if total.false_passes > 0 || total.unscored > 0 || total.uncaused_unknowns > 0 {
        1
    } else {
        0
    };

    ScoreSummary {
        s1,
        s2,
        total_false_passes: total.false_passes,
        total_unscored: total.unscored,
        total_uncaused_unknowns: total.uncaused_unknowns,
        offending,
        exit_code,
    }
}

pub fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn push_opt_str(out: &mut String, v: Option<&str>) {
    match v {
        Some(s) => out.push_str(&escape_json_str(s)),
        None => out.push_str("null"),
    }
}

fn push_opt_usize(out: &mut String, v: Option<usize>) {
    match v {
        Some(n) => {
            let _ = write!(out, "{n}");
        }
        None => out.push_str("null"),
    }
}

fn push_opt_f64_4(out: &mut String, v: Option<f64>) {
    match v {
        Some(x) => {
            let _ = write!(out, "{x:.4}");
        }
        None => out.push_str("null"),
    }
}

fn push_opt_f64_load(out: &mut String, v: Option<f64>) {
    match v {
        Some(x) if x.is_finite() => {
            let _ = write!(out, "{x:.2}");
        }
        _ => out.push_str("null"),
    }
}

fn push_envelope_prefix(out: &mut String, metric: &str, meta: &RunMeta) {
    out.push('{');
    out.push_str("\"schema\":\"verynbench/0\"");
    out.push_str(",\"metric\":");
    out.push_str(&escape_json_str(metric));
    out.push_str(",\"harness\":\"veryn-verify/benches/soundness\"");
    out.push_str(",\"veryn_version\":");
    out.push_str(&escape_json_str(&meta.veryn_version));
    out.push_str(",\"commit\":");
    push_opt_str(out, meta.commit.as_deref());
    out.push_str(",\"date\":");
    out.push_str(&escape_json_str(&meta.date));
    out.push_str(",\"machine\":{\"os\":");
    out.push_str(&escape_json_str(meta.machine.os));
    out.push_str(",\"arch\":");
    out.push_str(&escape_json_str(meta.machine.arch));
    out.push_str(",\"logical_cpus\":");
    push_opt_usize(out, meta.machine.logical_cpus);
    out.push_str(",\"load_average\":");
    push_opt_f64_load(out, meta.machine.load_average);
    out.push('}');
    out.push_str(",\"params\":{\"corpus\":");
    out.push_str(&escape_json_str(&meta.corpus));
    let _ = write!(
        out,
        ",\"lanes\":{},\"scenarios\":{},\"matrix_blake3\":",
        meta.lanes, meta.scenarios
    );
    out.push_str(&escape_json_str(&meta.matrix_blake3));
    let _ = write!(out, ",\"z\":{:.2}}}", meta.z);
    out.push_str(",\"results\":[");
}

fn push_envelope_suffix(out: &mut String, meta: &RunMeta) {
    out.push_str("],\"raw\":");
    push_opt_str(out, meta.raw.as_deref());
    out.push('}');
}

pub fn render_s1_line(meta: &RunMeta, s1: &[S1Lane]) -> String {
    let mut out = String::new();
    push_envelope_prefix(&mut out, "S1", meta);
    for (i, row) in s1.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"lane\":");
        out.push_str(&escape_json_str(&row.lane));
        let _ = write!(
            out,
            ",\"n\":{},\"n_expected_static_candidate\":{},\"n_expected_unknown\":{},\"false_passes\":",
            row.n, row.n_expected_static_candidate, row.n_expected_unknown
        );
        push_opt_usize(&mut out, row.false_passes);
        out.push_str(",\"rate\":");
        push_opt_f64_4(&mut out, row.rate);
        out.push_str(",\"wilson_low\":");
        push_opt_f64_4(&mut out, row.wilson_low);
        out.push_str(",\"wilson_high\":");
        push_opt_f64_4(&mut out, row.wilson_high);
        let _ = write!(
            out,
            ",\"credible_n\":{},\"families\":{},\"credible_rate\":",
            row.credible_n, row.families
        );
        push_opt_f64_4(&mut out, row.credible_rate);
        out.push_str(",\"credible_wilson_low\":");
        push_opt_f64_4(&mut out, row.credible_wilson_low);
        out.push_str(",\"credible_wilson_high\":");
        push_opt_f64_4(&mut out, row.credible_wilson_high);
        out.push('}');
    }
    push_envelope_suffix(&mut out, meta);
    out
}

pub fn render_s2_line(meta: &RunMeta, s2: &[S2Lane]) -> String {
    let mut out = String::new();
    push_envelope_prefix(&mut out, "S2", meta);
    for (i, row) in s2.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"lane\":");
        out.push_str(&escape_json_str(&row.lane));
        let _ = write!(
            out,
            ",\"ran\":{},\"not_run\":{},\"established\":{},\"static_candidate\":{},\"unknown\":{},\"unsupported\":{},\"unknown_rate\":",
            row.ran,
            row.not_run,
            row.established,
            row.static_candidate,
            row.unknown,
            row.unsupported
        );
        push_opt_f64_4(&mut out, row.unknown_rate);
        out.push_str(",\"wilson_low\":");
        push_opt_f64_4(&mut out, row.wilson_low);
        out.push_str(",\"wilson_high\":");
        push_opt_f64_4(&mut out, row.wilson_high);
        let _ = write!(
            out,
            ",\"silent_unknowns\":{},\"uncaused_unknowns\":{},\"causes\":{{",
            row.silent_unknowns, row.uncaused_unknowns
        );
        for (j, (cause, count)) in row.causes.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push_str(&escape_json_str(cause));
            let _ = write!(out, ":{count}");
        }
        out.push_str("}}");
    }
    push_envelope_suffix(&mut out, meta);
    out
}

pub fn render_raw_tsv(rows: &[ScoreRow]) -> String {
    let mut out = String::from("lane\tscenario\texpected\tobserved\tstate\tfalse_pass\tcauses\n");
    for row in rows {
        let (observed_label, causes_joined) = match &row.observed {
            ObservedOutcome::NotRun => ("NotRun", String::new()),
            ObservedOutcome::Unsupported => ("Unsupported", String::new()),
            ObservedOutcome::Reported { verdict, causes } => {
                let mut sorted = causes.clone();
                sorted.sort();
                (verdict.as_str(), sorted.join(","))
            }
        };
        let fp = if is_false_pass(row.expected, &row.observed) {
            "yes"
        } else {
            "no"
        };
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.lane,
            row.scenario,
            row.expected.as_str(),
            observed_label,
            row.conformance_state,
            fp,
            if causes_joined.is_empty() {
                "\"\""
            } else {
                &causes_joined
            }
        );
    }
    out
}

/// Howard Hinnant's civil-from-days algorithm, UTC RFC 3339 with seconds and `Z`.
pub fn format_rfc3339(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let sod = epoch_secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_rfc3339(secs)
}

pub fn detect_machine() -> MachineInfo {
    let logical_cpus = std::thread::available_parallelism().map(usize::from).ok();
    let load_average = detect_load_average();
    MachineInfo {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        logical_cpus,
        load_average,
    }
}

fn detect_load_average() -> Option<f64> {
    if cfg!(target_os = "macos") {
        let output = Command::new("/usr/sbin/sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = std::str::from_utf8(&output.stdout).ok()?;
        text.split_whitespace()
            .find(|tok| *tok != "{" && *tok != "}")
            .and_then(|tok| tok.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    } else if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string("/proc/loadavg").ok()?;
        text.split_whitespace()
            .next()
            .and_then(|tok| tok.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    } else {
        None
    }
}

pub fn detect_commit(repo_root: &Path) -> Option<String> {
    let head = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !head.status.success() {
        return None;
    }
    let sha = std::str::from_utf8(&head.stdout).ok()?.trim().to_owned();
    if sha.is_empty() {
        return None;
    }
    let status = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["status", "--porcelain"])
        .output()
        .ok()?;
    if !status.status.success() {
        return None;
    }
    if !status.stdout.is_empty() {
        Some(format!("{sha}+dirty"))
    } else {
        Some(sha)
    }
}

pub fn first_disagreement_line(expected: &[u8], actual: &[u8]) -> Option<usize> {
    if expected == actual {
        return None;
    }
    let exp_lines: Vec<&[u8]> = expected.split(|&b| b == b'\n').collect();
    let act_lines: Vec<&[u8]> = actual.split(|&b| b == b'\n').collect();
    let common = exp_lines.len().min(act_lines.len());
    for i in 0..common {
        if exp_lines[i] != act_lines[i] {
            return Some(i + 1);
        }
    }
    Some(common + 1)
}
