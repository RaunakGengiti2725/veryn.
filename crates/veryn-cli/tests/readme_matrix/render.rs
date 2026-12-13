use std::{collections::BTreeMap, fmt::Write, fs, path::Path};

const SOURCE: &str = "fixtures/conformance/matrix.tsv";

#[derive(Debug, PartialEq)]
pub struct Rendered {
    pub readme: String,
    pub blockers: String,
}

pub fn from_root(root: &Path) -> Result<Rendered, String> {
    let input = fs::read_to_string(root.join(SOURCE)).map_err(|e| format!("{SOURCE}: {e}"))?;
    render(&input).map_err(|e| format!("{SOURCE}: {e}"))
}

#[derive(Default)]
struct Lane<'a> {
    cells: BTreeMap<&'a str, char>,
    counts: [usize; 4],
    blockers: String,
}

fn summary([p, f, u, n]: [usize; 4]) -> String {
    format!("Passed={p} Failed={f} Unsupported={u} NotRun={n}")
}

pub fn render(input: &str) -> Result<Rendered, String> {
    let mut lines = input.lines().peekable();
    if lines.next() != Some("lane\tscenario\tstate\tdetail") {
        return Err("wrong matrix header".into());
    }
    let mut lanes = BTreeMap::<&str, Lane>::new();
    let mut order = Vec::new();
    let mut scenarios = Vec::new();
    let mut totals = [0; 4];
    while let Some(line) = lines.next_if(|line| line.contains('\t')) {
        let mut fields = line.split('\t');
        let (Some(name), Some(id), Some(state), Some(detail), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err("expected four fields per row".into());
        };
        if name.is_empty()
            || id.is_empty()
            || [name, id].iter().any(|s| s.contains(['|', '<', '\r']))
        {
            return Err("empty or invalid lane or scenario".into());
        }
        let (index, cell) = match state {
            "Passed" => (0, 'P'),
            "Failed" => (1, 'F'),
            "Unsupported" => (2, 'U'),
            "NotRun" => (3, '-'),
            _ => return Err(format!("unknown state: {state}")),
        };
        let lane = lanes.entry(name).or_insert_with(|| {
            order.push(name);
            Lane::default()
        });
        if lane.cells.insert(id, cell).is_some() {
            return Err(format!("duplicate row: {name} {id}"));
        }
        if detail.contains(['`', '<', '>', '\r']) {
            return Err(format!("unsafe detail: {name} {id}"));
        }
        if state != "Passed" {
            if detail.trim().is_empty() {
                return Err(format!("empty detail: {name} {id}"));
            }
            writeln!(lane.blockers, "- {id}: {state}. {detail}").unwrap();
        }
        if !scenarios.contains(&id) {
            scenarios.push(id);
        }
        lane.counts[index] += 1;
        totals[index] += 1;
    }
    if lanes.is_empty() {
        return Err("matrix has no rows".into());
    }
    // Each lane is a subset of the union, and duplicate rows were rejected.
    if lanes
        .values()
        .any(|lane| lane.cells.len() != scenarios.len())
    {
        return Err("lanes have different scenario sets".into());
    }
    let mut expected = lanes
        .iter()
        .map(|(name, lane)| (format!("lane {name}"), summary(lane.counts)))
        .collect::<BTreeMap<_, _>>();
    while let Some(line) = lines.next_if(|line| line.starts_with("lane ")) {
        let (label, counts) = line.split_once(": ").ok_or("invalid lane summary")?;
        if expected.remove(label).as_deref() != Some(counts) {
            return Err(format!("incorrect or duplicate summary: {line}"));
        }
    }
    if !expected.is_empty() {
        return Err("missing lane summary".into());
    }
    let total = format!(
        "total {}: {}",
        totals.iter().sum::<usize>(),
        summary(totals)
    );
    if lines.next() != Some(total.as_str()) {
        return Err("missing or incorrect total".into());
    }
    if lines.next().is_some() {
        return Err("unrecognized line after total".into());
    }

    let header = format!("Generated from {SOURCE}. Do not edit by hand.\n");
    let mut blockers = header.clone();
    let mut out = format!("{header}\n");
    out.push_str("| Lane | Status | Passed | Failed | Unsupported | Not run |\n");
    out.push_str("| --- | --- | ---: | ---: | ---: | ---: |\n");
    for name in &order {
        let lane = &lanes[name];
        let [p, f, u, n] = lane.counts;
        let status = if p == scenarios.len() {
            "all passed"
        } else {
            "coverage only"
        };
        writeln!(out, "| {name} | {status} | {p} | {f} | {u} | {n} |").unwrap();
        if !lane.blockers.is_empty() {
            write!(blockers, "\n## {name}\n\n{}", lane.blockers).unwrap();
        }
    }
    if blockers == header {
        blockers.push_str("\nNo blockers.\n");
    }
    out.push_str("\nall passed: every conformance scenario passed for this route in the test harness. coverage only: at least one scenario did not pass.\n");
    writeln!(out, "\n| Scenario | {} |", order.join(" | ")).unwrap();
    writeln!(out, "| --- |{}", " --- |".repeat(order.len())).unwrap();
    for id in scenarios {
        write!(out, "| {id} |").unwrap();
        for name in &order {
            write!(out, " {} |", lanes[name].cells[id]).unwrap();
        }
        out.push('\n');
    }
    out.push_str("\nP = passed, F = failed, U = unsupported, - = not run.\n");
    out.push_str("Blockers for every cell that did not pass: docs/conformance-blockers.md\n");
    if out.contains("Tier 1") || blockers.contains("Tier 1") {
        return Err("unsupported promotion claim in matrix".into());
    }
    Ok(Rendered {
        readme: out,
        blockers,
    })
}
