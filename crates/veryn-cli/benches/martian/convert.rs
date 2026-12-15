use super::{HEADER, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const MODEL: &str = "anthropic_claude-opus-4-5-20251101";

#[derive(Deserialize)]
struct Evaluation {
    skipped: bool,
    errors_count: usize,
    total_golden: usize,
    total_candidates: usize,
    true_positives: Vec<Golden>,
    false_negatives: Vec<Golden>,
    false_positives: Vec<FalsePositive>,
}

#[derive(Deserialize)]
struct Golden {
    golden_comment: String,
    category: Option<String>,
    matched_candidate: Option<String>,
}

#[derive(Deserialize)]
struct FalsePositive {
    candidate: String,
}

#[derive(Deserialize)]
struct Candidate {
    text: String,
}

type Reviews<T> = BTreeMap<String, BTreeMap<String, T>>;

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn field(value: &str) -> Result<&str> {
    if value.is_empty() || value.contains(['\t', '\r', '\n']) {
        return Err("invalid TSV field".into());
    }
    Ok(value)
}

fn categories(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for file in fs::read_dir(dir)? {
        let path = file?.path();
        if path.extension().is_none_or(|s| s != "json") {
            continue;
        }
        for pr in read::<Vec<Value>>(&path)? {
            for item in pr["comments"].as_array().ok_or("missing comments")? {
                let text = item["comment"].as_str().ok_or("missing golden")?;
                let category = item["category"].as_str().ok_or("missing category")?;
                if map
                    .insert(text.to_owned(), category.to_owned())
                    .is_some_and(|old| old != category)
                {
                    return Err("conflicting categories".into());
                }
            }
        }
    }
    if map.is_empty() {
        return Err("empty golden directory".into());
    }
    Ok(map)
}

fn candidate_rows(
    prefix: &str,
    eval: &Evaluation,
    candidates: &[Candidate],
    groups: &[Vec<usize>],
    rows: &mut Vec<String>,
) -> Result<()> {
    let false_positives: BTreeSet<_> = eval
        .false_positives
        .iter()
        .map(|x| x.candidate.as_str())
        .collect();
    let mut texts: Vec<_> = candidates.iter().map(|c| c.text.as_str()).collect();
    // The judge falls back to raw comments when extraction has no entry.
    // Only accept this reconstruction when the evaluation accounts for every item.
    if texts.is_empty() && eval.total_candidates > 0 {
        texts.extend(false_positives.iter().copied());
    }
    if texts.len() != eval.total_candidates {
        return Err("candidate count mismatch".into());
    }
    let mut ids = vec![None; texts.len()];
    for (group, indexes) in groups.iter().enumerate() {
        for &index in indexes {
            if ids
                .get_mut(index)
                .ok_or("bad candidate index")?
                .replace(group)
                .is_some()
            {
                return Err("overlapping groups".into());
            }
        }
    }
    let mut seen = BTreeSet::new();
    for (id, text) in texts.into_iter().enumerate() {
        // Martian keys candidate verdicts by exact text, not by occurrence.
        if !seen.insert(text) {
            continue;
        }
        let group = if groups.is_empty() {
            id
        } else {
            ids[id].ok_or("missing group")?
        };
        let matched = u8::from(!false_positives.contains(text));
        rows.push(format!("{prefix}\tcandidate\t{id}\t\t{group}\t{matched}"));
    }
    if !false_positives.is_subset(&seen) {
        return Err("unknown false positive".into());
    }
    for hit in &eval.true_positives {
        let text = hit.matched_candidate.as_deref().ok_or("missing match")?;
        if !seen.contains(text) || false_positives.contains(text) {
            return Err("inconsistent match".into());
        }
    }
    Ok(())
}

pub(super) fn table(root: &Path) -> Result<String> {
    let offline = root.join("offline");
    let dir = offline.join("results").join(MODEL);
    let evaluations: Reviews<Evaluation> = read(&dir.join("evaluations.json"))?;
    let candidates: Reviews<Vec<Candidate>> = read(&dir.join("candidates.json"))?;
    let groups: Reviews<Vec<Vec<usize>>> = read(&dir.join("dedup_groups.json"))?;
    let categories = categories(&offline.join("golden_comments"))?;
    let dashboard: Value = read(&offline.join("analysis/benchmark_dashboard.json"))?;
    let tools = dashboard["models"][MODEL]["tools"]
        .as_array()
        .ok_or("missing tool inventory")?;
    let mut rows = Vec::new();
    for (pr, reviews) in &evaluations {
        for tool in tools {
            let tool = field(tool.as_str().ok_or("invalid tool")?)?;
            let prefix = format!("{tool}\t{}", field(pr)?);
            let eval = reviews.get(tool).ok_or("missing evaluation")?;
            if eval.skipped
                || eval.errors_count != 0
                || eval.total_golden != eval.true_positives.len() + eval.false_negatives.len()
            {
                return Err(format!("incomplete evaluation: {prefix}").into());
            }
            let mut golden = BTreeMap::new();
            for (matches, bit) in [(&eval.true_positives, 1), (&eval.false_negatives, 0)] {
                for item in matches {
                    let category = item
                        .category
                        .as_ref()
                        .filter(|c| !c.is_empty())
                        .or_else(|| categories.get(&item.golden_comment))
                        .map_or("uncategorized", String::as_str);
                    if golden
                        .insert(&item.golden_comment, (field(category)?, bit))
                        .is_some()
                    {
                        return Err("duplicate golden".into());
                    }
                }
            }
            for (id, (category, bit)) in golden.values().enumerate() {
                rows.push(format!("{prefix}\tgolden\t{id}\t{category}\t\t{bit}"));
            }
            candidate_rows(
                &prefix,
                eval,
                candidates
                    .get(pr)
                    .and_then(|m| m.get(tool))
                    .map_or(&[], Vec::as_slice),
                groups
                    .get(pr)
                    .and_then(|m| m.get(tool))
                    .map_or(&[], Vec::as_slice),
                &mut rows,
            )?;
        }
    }
    if rows.is_empty() {
        return Err("empty evaluations".into());
    }
    rows.sort_unstable();
    Ok(format!("{HEADER}\n{}\n", rows.join("\n")))
}
