use std::collections::BTreeSet;

const WORKFLOW: &str = include_str!("../../../.github/workflows/release.yml");
const STAGE: &str = include_str!("../../../npm/stage.sh");
const LOOP: &str = "          for target in ";
const NOTES: &str = "          cat > notes.md <<'EOF'";
const LINUX: [&str; 2] = ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"];
const MAC: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

type Check<T> = Result<T, &'static str>;

fn one<T>(mut matches: impl Iterator<Item = T>, error: &'static str) -> Check<T> {
    let found = matches.next().ok_or(error)?;
    if matches.next().is_some() {
        return Err(error);
    }
    Ok(found)
}

// Only the named, indented blocks of the checked-in workflow are supported.
fn block<'a>(lines: &[&'a str], heading: &'static str) -> Check<Vec<&'a str>> {
    let index = one(
        lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| (*line == heading).then_some(i)),
        heading,
    )?;
    let indent = heading.len() - heading.trim_start().len();
    Ok(lines[index + 1..]
        .iter()
        .copied()
        .take_while(|line| line.trim().is_empty() || line.len() - line.trim_start().len() > indent)
        .collect())
}

fn choices<'a>(notes: &[&'a str], prefix: &'static str) -> Check<Vec<&'a str>> {
    let line = one(
        notes.iter().filter_map(|line| line.strip_prefix(prefix)),
        prefix,
    )?;
    line.split(" or ")
        .map(|choice| {
            choice
                .strip_prefix('`')
                .and_then(|s| s.strip_suffix('`'))
                .ok_or("notes quoting")
        })
        .collect()
}

fn compare(mut actual: Vec<&str>, mut expected: Vec<&str>, error: &'static str) -> Check<()> {
    actual.sort_unstable();
    expected.sort_unstable();
    if actual != expected {
        return Err(error);
    }
    Ok(())
}

fn check(workflow: &str, stage: &str) -> Check<()> {
    let jobs = block(&workflow.lines().collect::<Vec<_>>(), "jobs:")?;
    let build = block(&jobs, "  build:")?;
    let strategy = block(&build, "    strategy:")?;
    let matrix = block(&strategy, "      matrix:")?;
    let include = block(&matrix, "        include:")?;
    let targets: Vec<_> = include
        .iter()
        .filter(|line| line.trim_start().starts_with('-'))
        .map(|line| {
            line.strip_prefix("          - target: ")
                .ok_or("matrix entry")
        })
        .collect::<Check<_>>()?;
    compare(targets.clone(), [LINUX, MAC].concat(), "matrix targets")?;

    let publish = block(&jobs, "  publish:")?;
    let members = one(
        publish.iter().filter_map(|line| line.strip_prefix(LOOP)),
        "publish loop",
    )?
    .strip_suffix("; do")
    .ok_or("loop terminator")?;
    compare(
        members.split_whitespace().collect(),
        targets.clone(),
        "publish targets",
    )?;

    let start = one(
        publish
            .iter()
            .enumerate()
            .filter_map(|(i, line)| (*line == NOTES).then_some(i)),
        "notes block",
    )?;
    let rest = &publish[start + 1..];
    let end = rest
        .iter()
        .position(|line| *line == "          EOF")
        .ok_or("notes terminator")?;
    let notes = &rest[..end];
    if notes
        .iter()
        .filter(|line| line.trim_start().starts_with("- "))
        .count()
        != 2
    {
        return Err("notes platforms");
    }
    compare(
        choices(notes, "          - Linux: ")?,
        LINUX.to_vec(),
        "Linux choices",
    )?;
    compare(
        choices(notes, "          - macOS: ")?,
        MAC.to_vec(),
        "macOS choices",
    )?;

    let staged = stage
        .lines()
        .filter_map(|line| {
            line.trim_start_matches([' ', '\t'])
                .strip_prefix("stage")
                .and_then(|s| s.strip_prefix(char::is_whitespace))
        })
        .map(|args| {
            let fields: Vec<_> = args.split_whitespace().collect();
            match fields.as_slice() {
                [target, _] => Ok(*target),
                _ => Err("stage entry"),
            }
        })
        .collect::<Check<_>>()?;
    compare(staged, targets, "stage targets")
}

#[test]
fn release_targets_reach_all_lists() {
    check(WORKFLOW, STAGE).unwrap();
}

fn with_loop(members: &[&str]) -> String {
    let line = WORKFLOW
        .lines()
        .find(|line| line.starts_with(LOOP))
        .unwrap();
    WORKFLOW.replace(line, &format!("{LOOP}{}; do", members.join(" ")))
}

fn with_choices(linux: [&str; 2], mac: [&str; 2]) -> String {
    let mut workflow = WORKFLOW.to_owned();
    for (label, [a, b]) in [("Linux", linux), ("macOS", mac)] {
        let prefix = format!("          - {label}: ");
        let line = WORKFLOW
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        workflow = workflow.replace(line, &format!("{prefix}`{a}` or `{b}`"));
    }
    workflow
}

#[test]
fn release_lists_allow_permutations() {
    let mut members: Vec<_> = WORKFLOW
        .lines()
        .find_map(|line| line.strip_prefix(LOOP))
        .unwrap()
        .strip_suffix("; do")
        .unwrap()
        .split_whitespace()
        .collect();
    members.reverse();
    check(&with_loop(&members), STAGE).unwrap();
    let entries: Vec<_> = STAGE
        .lines()
        .filter(|line| line.starts_with("stage "))
        .collect();
    let reversed = entries.iter().rev().copied().collect::<Vec<_>>().join("\n");
    check(WORKFLOW, &STAGE.replace(&entries.join("\n"), &reversed)).unwrap();
    for linux in [LINUX, [LINUX[1], LINUX[0]]] {
        for mac in [MAC, [MAC[1], MAC[0]]] {
            check(&with_choices(linux, mac), STAGE).unwrap();
        }
    }
    let unrelated =
        format!("{WORKFLOW}\n  unrelated:\n{LOOP}other; do\n          - Linux: `other`\n");
    check(&unrelated, STAGE).unwrap();
}

#[test]
fn indented_stage_calls_still_count() {
    let entry = STAGE
        .lines()
        .find(|line| line.starts_with("stage "))
        .unwrap();
    for indent in ["  ", "\t"] {
        let duplicate = format!("{STAGE}\n{indent}{entry}");
        let extra = format!("{STAGE}\n{indent}stage other-target other-package");
        let comment = format!("{STAGE}\n{indent}# {entry}");
        assert_eq!(check(WORKFLOW, &duplicate), Err("stage targets"));
        assert_eq!(check(WORKFLOW, &extra), Err("stage targets"));
        check(WORKFLOW, &comment).unwrap();
        check(
            WORKFLOW,
            &STAGE.replacen(entry, &format!("{indent}{entry}"), 1),
        )
        .unwrap();
    }
}

#[test]
fn release_lists_reject_drift() {
    let targets = [LINUX, MAC].concat();
    let missing = with_loop(&targets[1..]);
    assert_eq!(check(&missing, STAGE), Err("publish targets"));
    let moved = format!("{missing}\n  unrelated:\n    name: {}\n", targets[0]);
    assert_eq!(check(&moved, STAGE), Err("publish targets"));
    let mut duplicate = targets.clone();
    duplicate.push(targets[0]);
    assert_eq!(
        duplicate.iter().collect::<BTreeSet<_>>(),
        targets.iter().collect::<BTreeSet<_>>()
    );
    assert_eq!(check(&with_loop(&duplicate), STAGE), Err("publish targets"));
    let mut extra = targets.clone();
    extra.push("other-target");
    assert_eq!(check(&with_loop(&extra), STAGE), Err("publish targets"));

    let linux = [MAC[0], LINUX[1]];
    let mac = [LINUX[0], MAC[1]];
    compare([linux, mac].concat(), targets, "global union").unwrap();
    assert_eq!(
        check(&with_choices(linux, mac), STAGE),
        Err("Linux choices")
    );
    let commented = STAGE.replacen("\nstage ", "\n# stage ", 1);
    assert_eq!(check(WORKFLOW, &commented), Err("stage targets"));
    let line = WORKFLOW
        .lines()
        .find(|line| line.starts_with(LOOP))
        .unwrap();
    assert_eq!(
        check(&WORKFLOW.replace(line, &format!("{line}\n{line}")), STAGE),
        Err("publish loop")
    );
    for (marker, error) in [("      matrix:", "      matrix:"), (NOTES, "notes block")] {
        let doubled = WORKFLOW.replace(marker, &format!("{marker}\n{marker}"));
        assert_eq!(check(&doubled, STAGE), Err(error));
    }
    let entry = STAGE
        .lines()
        .find(|line| line.starts_with("stage "))
        .unwrap();
    assert_eq!(
        check(WORKFLOW, &format!("{STAGE}\n{entry}")),
        Err("stage targets")
    );
    let extra_os = WORKFLOW.replace(
        NOTES,
        &format!("{NOTES}\n          - Other: `other-target`"),
    );
    assert_eq!(check(&extra_os, STAGE), Err("notes platforms"));
}
