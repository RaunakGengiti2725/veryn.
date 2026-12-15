use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[path = "../../veryn-lang/tests/shared_scope_wave1/digest.rs"]
mod digest;

const DATASET_COMMIT: &str = "e0891d4e1223461ed592be4d3f26d852f3b16b9a";
const STRATA: [(&str, &str, &str); 5] = [
    (
        "cal_dot_com",
        "TypeScript",
        "f8d88e88392b4349c418ea844fce5d19b29b48c5ebc34a1501d849f126478750",
    ),
    (
        "discourse",
        "Ruby",
        "d5d8d02f32823d7196333f463d6a154b3ac55da93ef3bb067464dff88918c854",
    ),
    (
        "grafana",
        "Go",
        "beeb065e0127232b663a68d174be5223ef0cf6068541306cd30e4bac72bab04b",
    ),
    (
        "keycloak",
        "Java",
        "aa89db36f36fe61bf86d367e8b07dfc9aec291a08cdbf3ef4c4d5bf5305b413d",
    ),
    (
        "sentry",
        "Python",
        "02342962b0d11a9ba190401e066a2c4e5d58c5ca561ca10d812194069b4a7d01",
    ),
];

const SCORED_SET_PARAGRAPH: &str = "The dataset has no pull request outside the 50 it scores, so the 10 practice pull requests above are held out from scoring. The headline B2 score for every tool, veryn included, is computed on the remaining 40 pull requests, with competitor scores on the same 40 recomputed from the dataset's saved verdicts without new judge calls. The score on all 50 is shown beside it, labeled as including the 10 practice pull requests. The 40 scored pull requests are the PR list minus the practice set.";

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn document() -> String {
    fs::read_to_string(root().join("benchmarks/r4/PRACTICE-PREREG.md")).unwrap()
}

fn section_body<'a>(doc: &'a str, heading: &str) -> &'a str {
    let (_, after) = doc
        .split_once(&format!("{heading}\n"))
        .unwrap_or_else(|| panic!("missing section {heading}"));
    match after.split_once("\n## ") {
        Some((body, _)) => body,
        None => after,
    }
}

fn rows<'a, const N: usize>(doc: &'a str, section: &str, header: &str) -> Vec<[&'a str; N]> {
    let mut table = doc
        .split_once(section)
        .unwrap_or_else(|| panic!("missing section {section}"))
        .1
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with('|'));
    assert_eq!(table.next(), Some(header));
    assert!(table.next().unwrap().starts_with("|---"));
    table
        .map(|line| {
            line.strip_prefix('|')
                .unwrap()
                .strip_suffix('|')
                .unwrap()
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect()
}

fn stratum_index(name: &str) -> usize {
    STRATA
        .iter()
        .position(|(s, _, _)| *s == name)
        .unwrap_or_else(|| panic!("unknown stratum {name}"))
}

#[test]
fn r4_practice_sections_in_order() {
    let doc = document();
    assert!(doc.is_ascii(), "PRACTICE-PREREG.md must be ASCII only");
    let headings: Vec<_> = doc.lines().filter(|line| line.starts_with('#')).collect();
    assert_eq!(
        headings,
        [
            "# R4 recall-first practice pre-registration",
            "## Dataset",
            "## PR list",
            "## Practice set",
            "## Scored set",
            "## Generator passes",
            "## Inputs",
            "## Judge",
            "## Metric and bar",
            "## Stop rule",
            "## Comment cap",
            "## Firewall",
            "## Threats to validity",
            "## Amendments",
        ]
    );
    assert_eq!(section_body(&doc, "## Amendments").trim(), "None.");
}

#[test]
fn r4_practice_dataset_totals() {
    let doc = document();
    let dataset = rows::<6>(
        &doc,
        "## Dataset\n",
        "| Golden file | Language | SHA-256 | PRs | Core goldens | All goldens |",
    );
    assert_eq!(dataset.len(), STRATA.len());

    let pr_list = rows::<4>(
        &doc,
        "## PR list\n",
        "| Stratum | PR URL | Core goldens | All goldens |",
    );
    let mut by_stratum: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    for [stratum, _url, core, all] in &pr_list {
        let entry = by_stratum.entry(*stratum).or_insert((0, 0, 0));
        entry.0 += 1;
        entry.1 += core.parse::<usize>().unwrap();
        entry.2 += all.parse::<usize>().unwrap();
    }

    let mut total_prs = 0;
    let mut total_core = 0;
    let mut total_all = 0;
    for (row, (stratum, lang, hash)) in dataset.iter().zip(STRATA.iter()) {
        assert_eq!(row[0], format!("{stratum}.json"));
        assert_eq!(row[1], *lang);
        assert_eq!(row[2], *hash);
        let prs = row[3].parse::<usize>().unwrap();
        let core = row[4].parse::<usize>().unwrap();
        let all = row[5].parse::<usize>().unwrap();
        assert_eq!(
            by_stratum.get(stratum).copied(),
            Some((prs, core, all)),
            "dataset row mismatch for {stratum}"
        );
        total_prs += prs;
        total_core += core;
        total_all += all;
    }

    assert_eq!(total_prs, 50);
    assert_eq!(total_core, 158);
    assert_eq!(total_all, 173);

    let body = section_body(&doc, "## Dataset");
    assert!(
        body.lines()
            .any(|l| l == format!("Total PRs: {total_prs}."))
    );
    assert!(
        body.lines()
            .any(|l| l == format!("Total core goldens: {total_core}."))
    );
    assert!(
        body.lines()
            .any(|l| l == format!("Total goldens: {total_all}."))
    );
}

#[test]
fn r4_practice_pr_list_is_complete() {
    let doc = document();
    let pr_list = rows::<4>(
        &doc,
        "## PR list\n",
        "| Stratum | PR URL | Core goldens | All goldens |",
    );
    assert_eq!(pr_list.len(), 50);

    let mut counts = [0usize; 5];
    let mut urls = BTreeSet::new();
    let mut prev: Option<(usize, &str)> = None;
    for [stratum, url, core, all] in &pr_list {
        let idx = stratum_index(stratum);
        counts[idx] += 1;
        assert!(urls.insert(*url), "duplicate PR URL: {url}");
        if let Some((p_idx, p_url)) = prev {
            assert!(
                (p_idx, p_url.as_bytes()) < (idx, url.as_bytes()),
                "PR list out of order at {stratum} {url}"
            );
        }
        prev = Some((idx, *url));
        let core_n = core.parse::<usize>().unwrap();
        let all_n = all.parse::<usize>().unwrap();
        assert!(core_n <= all_n, "core > all for {url}");
    }
    assert_eq!(counts, [10; 5]);

    let mut sorted_urls: Vec<&str> = urls.into_iter().collect();
    sorted_urls.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let mut payload = String::new();
    for url in sorted_urls {
        payload.push_str(url);
        payload.push('\n');
    }
    let expected_sha = digest::sha256(payload.as_bytes());
    let body = section_body(&doc, "## PR list");
    assert!(
        body.lines()
            .any(|l| l == format!("URL list SHA-256: `{expected_sha}`.")),
        "URL list SHA-256 line missing or mismatched (expected {expected_sha})"
    );
}

#[test]
fn r4_practice_selection_follows_rule() {
    let doc = document();
    let expected_seed = format!("{DATASET_COMMIT}:r4-practice");
    let body = section_body(&doc, "## Practice set");
    assert!(
        body.lines()
            .any(|l| l == format!("Seed: `{expected_seed}`.")),
        "Seed line missing or mismatched"
    );

    let pr_list = rows::<4>(
        &doc,
        "## PR list\n",
        "| Stratum | PR URL | Core goldens | All goldens |",
    );
    type PracticeRow<'a> = (&'a str, &'a str, String, &'a str, &'a str);
    let mut by_stratum: BTreeMap<usize, Vec<PracticeRow<'_>>> = BTreeMap::new();
    for [stratum, url, core, all] in pr_list {
        let key = digest::sha256(format!("{expected_seed}\n{url}").as_bytes());
        by_stratum
            .entry(stratum_index(stratum))
            .or_default()
            .push((stratum, url, key, core, all));
    }

    let mut expected = Vec::new();
    for idx in 0..STRATA.len() {
        let group = by_stratum.get_mut(&idx).unwrap();
        group.sort_by(|a, b| a.2.as_bytes().cmp(b.2.as_bytes()));
        expected.extend(group.iter().take(2).cloned());
    }

    let practice = rows::<5>(
        &doc,
        "## Practice set\n",
        "| Stratum | PR URL | Selection key | Core goldens | All goldens |",
    );
    let actual: Vec<PracticeRow<'_>> = practice
        .into_iter()
        .map(|[s, u, k, c, a]| (s, u, k.to_owned(), c, a))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn r4_practice_bar_and_budget() {
    let doc = document();
    let practice = rows::<5>(
        &doc,
        "## Practice set\n",
        "| Stratum | PR URL | Selection key | Core goldens | All goldens |",
    );
    let n: usize = practice
        .iter()
        .map(|row| row[3].parse::<usize>().unwrap())
        .sum();
    let b = (73 * n).div_ceil(100);
    let j = n * 66;

    let practice_body = section_body(&doc, "## Practice set");
    assert!(
        practice_body
            .lines()
            .any(|l| l == format!("Practice core goldens: {n}.")),
        "missing Practice core goldens line for {n}"
    );
    assert!(
        practice_body
            .lines()
            .any(|l| l == format!("Bar: {b} of {n} core goldens (73.0 percent, rounded up).")),
        "missing Bar line for {b} of {n}"
    );

    let passes_body = section_body(&doc, "## Generator passes");
    assert!(
        passes_body
            .lines()
            .any(|l| l == "Candidates per PR at most: 66 (10 + 12 x 3 + 10 + 10)."),
        "missing Candidates per PR at most line"
    );

    let judge_body = section_body(&doc, "## Judge");
    assert!(
        judge_body
            .lines()
            .any(|l| l == format!("Judge budget per round: {j} calls ({n} x 66, the worst case).")),
        "missing Judge budget line for {j} ({n} x 66)"
    );

    let pr_list = rows::<4>(
        &doc,
        "## PR list\n",
        "| Stratum | PR URL | Core goldens | All goldens |",
    );
    let practice_urls: BTreeSet<&str> = practice.iter().map(|row| row[1]).collect();
    let mut all_cap3 = 0usize;
    let mut all_core = 0usize;
    let mut scored_cap3 = 0usize;
    let mut scored_core = 0usize;
    for [_stratum, url, core, _all] in pr_list {
        let c = core.parse::<usize>().unwrap();
        all_core += c;
        all_cap3 += c.min(3);
        if !practice_urls.contains(url) {
            scored_core += c;
            scored_cap3 += c.min(3);
        }
    }
    let cap_sentence = format!(
        "A 3-comment cap limits recall to {all_cap3} of {all_core} core goldens on all 50 pull requests and to {scored_cap3} of {scored_core} on the 40 scored ones."
    );
    let cap_body = section_body(&doc, "## Comment cap");
    assert!(
        cap_body.contains(&cap_sentence),
        "missing or mismatched comment cap sentence: expected `{cap_sentence}`"
    );
}

#[test]
fn r4_practice_prompts_are_pinned() {
    let doc = document();
    let passes = rows::<8>(
        &doc,
        "## Generator passes\n",
        "| Pass | Engine | Command | Input | Focus | Item cap | Prompt file | Prompt SHA-256 |",
    );
    assert_eq!(passes.len(), 4);

    let expected_passes = [
        (
            "P1",
            "`claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5`",
        ),
        (
            "P2",
            "`claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5`",
        ),
        (
            "P3",
            "`claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5`",
        ),
        ("P4", "`VERYN_R4_CODEX_CMD`"),
    ];

    let mut p1_prompt = None;
    let mut p4_prompt = None;
    let base = root().join("benchmarks/r4");

    for ([pass, _engine, cmd, _input, _focus, cap, file, hash], (exp_pass, exp_cmd)) in
        passes.into_iter().zip(expected_passes)
    {
        assert_eq!(pass, exp_pass, "pass id/order mismatch");
        assert_eq!(cmd, exp_cmd, "command mismatch for {pass}");
        if pass == "P1" {
            p1_prompt = Some(file);
        }
        if pass == "P4" {
            p4_prompt = Some(file);
        }
        let bytes = fs::read(base.join(file)).unwrap_or_else(|e| panic!("read {file}: {e}"));
        assert_eq!(digest::sha256(&bytes), hash, "SHA-256 mismatch for {file}");
        assert!(bytes.is_ascii(), "{file} must be ASCII");
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(
            text.ends_with('\n') && !text.ends_with("\n\n"),
            "{file} must end with exactly one newline"
        );
        for (i, line) in text.lines().enumerate() {
            assert!(
                !line.ends_with([' ', '\t']),
                "{file}:{} has trailing whitespace",
                i + 1
            );
        }
        for placeholder in ["{title}", "{description}", "{diff}"] {
            assert_eq!(
                text.matches(placeholder).count(),
                1,
                "{file} must contain {placeholder} exactly once"
            );
        }
        if pass == "P2" {
            assert_eq!(
                text.matches("{path}").count(),
                1,
                "{file} must contain {{path}} exactly once"
            );
        } else {
            assert_eq!(
                text.matches("{path}").count(),
                0,
                "{file} must not contain {{path}}"
            );
        }
        let cap_phrase = format!("List at most {cap} defects");
        assert!(text.contains(&cap_phrase), "{file} missing `{cap_phrase}`");
    }

    assert!(p1_prompt.is_some());
    assert_eq!(p1_prompt, p4_prompt, "P1 and P4 must share the same prompt");
}

#[test]
fn r4_practice_registers_no_result() {
    let doc = document();
    assert!(
        !doc.lines().any(|line| line.trim() == "## Results"),
        "pre-registration must not contain ## Results"
    );
    for (i, line) in doc.lines().enumerate() {
        for needle in ["recall:", "Recall:"] {
            if let Some((_, rest)) = line.split_once(needle) {
                let first = rest.trim_start().as_bytes().first().copied();
                assert!(
                    !first.is_some_and(|b| b.is_ascii_digit()),
                    "measured result found on line {}: {line}",
                    i + 1
                );
            }
        }
    }
    assert_eq!(
        section_body(&doc, "## Scored set").trim(),
        SCORED_SET_PARAGRAPH
    );
}
