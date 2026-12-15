use super::{HEADER, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn permille(n: u64, d: u64) -> Option<u64> {
    (1000 * n + d / 2).checked_div(d)
}

#[derive(Default)]
struct Counts {
    golden: [(u64, u64); 3],
    groups: BTreeMap<(String, String), (u64, bool)>,
}

type Scores<'a> = BTreeMap<(&'a str, &'static str), Value>;

pub(super) fn pooled(table: &str) -> Result<Scores<'_>> {
    let mut lines = table.lines();
    if lines.next() != Some(HEADER) {
        return Err("invalid verdicts header".into());
    }
    let mut tools = BTreeMap::<_, Counts>::new();
    let mut seen = BTreeSet::new();
    for line in lines {
        let [tool, pr, kind, id, category, group, bit]: [&str; 7] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| "expected seven verdict fields")?;
        if [tool, pr, id].contains(&"") || !seen.insert((tool, pr, kind, id)) {
            return Err("empty or duplicate verdict identity".into());
        }
        let matched = match bit {
            "0" => false,
            "1" => true,
            _ => return Err("invalid matched bit".into()),
        };
        let counts = tools.entry(tool).or_default();
        match kind {
            "golden" if group.is_empty() => {
                let first = match category {
                    "api" | "bug" | "concurrency" | "data" | "security" => 0,
                    "perf" | "test_gap" | "doc_defect" => 1,
                    "style" | "speculative" => 2,
                    // The dashboard's all profile is also an explicit category set.
                    "uncategorized" => 3,
                    _ => return Err("unknown golden category".into()),
                };
                for (tp, missed) in &mut counts.golden[first..] {
                    if matched {
                        *tp += 1;
                    } else {
                        *missed += 1;
                    }
                }
            }
            "candidate" if category.is_empty() && !group.is_empty() => {
                let entry = counts.groups.entry((pr.into(), group.into())).or_default();
                entry.0 += 1;
                entry.1 |= matched;
            }
            _ => return Err("invalid verdict kind or fields".into()),
        }
    }
    if tools.is_empty() {
        return Err("no verdicts".into());
    }
    let mut scores = BTreeMap::new();
    for (tool, counts) in tools {
        let fp: u64 = counts.groups.values().filter(|g| !g.1).map(|g| g.0).sum();
        for (profile, (tp, missed)) in ["strict", "core", "all"].into_iter().zip(counts.golden) {
            scores.insert(
                (tool, profile),
                json!({
                    "tp":tp,"fp":fp,"fn":missed,
                    "precision_permille":permille(tp,tp+fp),
                    "recall_permille":permille(tp,tp+missed),
                    "f2_permille":permille(5*tp,5*tp+4*missed+fp)
                }),
            );
        }
    }
    Ok(scores)
}
