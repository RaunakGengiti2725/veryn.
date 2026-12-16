use std::collections::{BTreeMap, BTreeSet};

const REPORT_FORMAT: &str = include_str!("../../../docs/report-format.md");
const VERSIONS: &str = include_str!("../../../docs/versions.md");
const STATS: &str = include_str!("../../../docs/stats.md");
const STATUSLINE: &str = include_str!("../../../docs/statusline.md");

struct Target<'a> {
    label: &'a str,
    file: &'a str,
    anchor: &'a str,
    heading: &'a str,
    doc: &'a str,
}

fn targets<'a>(versions: &'a str, stats: &'a str, statusline: &'a str) -> [Target<'a>; 3] {
    [
        Target {
            label: "Project report",
            file: "versions.md",
            anchor: "project-report",
            heading: "## Project report",
            doc: versions,
        },
        Target {
            label: "Statistics",
            file: "stats.md",
            anchor: "shared-route",
            heading: "## Shared route",
            doc: stats,
        },
        Target {
            label: "Statusline",
            file: "statusline.md",
            anchor: "output-format",
            heading: "## Output format",
            doc: statusline,
        },
    ]
}

fn strip_up_to_3_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    if spaces > 3 {
        return None;
    }
    let rest = &line[spaces..];
    if rest.starts_with('\t') {
        return None;
    }
    Some(rest)
}

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let rest = strip_up_to_3_spaces(line)?;
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = rest.chars().take_while(|&c| c == marker).count();
    if len < 3 {
        return None;
    }
    if marker == '`' && rest[len..].contains('`') {
        return None;
    }
    Some((marker, len))
}

fn is_fence_close(line: &str, marker: char, open_len: usize) -> bool {
    let Some(rest) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let len = rest.chars().take_while(|&c| c == marker).count();
    len >= open_len && rest[len..].trim().is_empty()
}

fn find_matching_backtick_run(s: &str, n: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            if i - start == n {
                return Some(start);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn is_list_item(line: &str) -> bool {
    let Some(rest) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let mut chars = rest.chars();
    let Some(marker) = chars.next() else {
        return false;
    };
    if !matches!(marker, '-' | '*' | '+') {
        return false;
    }
    let after = chars.as_str();
    after.is_empty() || after.starts_with([' ', '\t'])
}

fn ends_paragraph(line: &str) -> bool {
    line.trim().is_empty()
        || parse_fence_open(line).is_some()
        || heading_level(line).is_some()
        || is_list_item(line)
        || strip_up_to_3_spaces(line).is_some_and(|l| l.starts_with("<!--"))
}

fn find_inline_comment_close(lines: &[&str], start_line: usize) -> Option<(usize, usize)> {
    for (idx, line) in lines.iter().enumerate().skip(start_line) {
        if ends_paragraph(line) {
            return None;
        }
        if let Some(end) = line.find("-->") {
            return Some((idx, end));
        }
    }
    None
}

fn prose_lines(doc: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = doc.lines().collect();
    let mut fence: Option<(char, usize)> = None;
    let mut out = Vec::new();
    let mut idx = 0;
    while idx < lines.len() {
        let line = lines[idx];
        let line_no = idx + 1;
        if let Some((marker, open_len)) = fence {
            if is_fence_close(line, marker, open_len) {
                fence = None;
            }
            idx += 1;
            continue;
        }
        if let Some(opened) = parse_fence_open(line) {
            fence = Some(opened);
            idx += 1;
            continue;
        }
        if let Some(after) = strip_up_to_3_spaces(line).and_then(|l| l.strip_prefix("<!--")) {
            if after.contains("-->") {
                idx += 1;
                continue;
            }
            idx += 1;
            while idx < lines.len() && !lines[idx].contains("-->") {
                idx += 1;
            }
            if idx < lines.len() {
                idx += 1;
            }
            continue;
        }

        let mut visible = String::new();
        let mut cur_idx = idx;
        let mut pos = 0;
        let mut current_line_no = line_no;
        loop {
            let cur = lines[cur_idx];
            if pos >= cur.len() {
                out.push((current_line_no, visible));
                idx = cur_idx + 1;
                break;
            }
            if cur.as_bytes()[pos] == b'`' {
                let run_len = cur[pos..].bytes().take_while(|&b| b == b'`').count();
                let after_open = pos + run_len;
                if let Some(rel) = find_matching_backtick_run(&cur[after_open..], run_len) {
                    let close_end = after_open + rel + run_len;
                    visible.push_str(&cur[pos..close_end]);
                    pos = close_end;
                } else {
                    visible.push_str(&cur[pos..after_open]);
                    pos = after_open;
                }
                continue;
            }
            if cur[pos..].starts_with("<!--") {
                let after_open = pos + 4;
                if let Some(rel_end) = cur[after_open..].find("-->") {
                    let after_close = after_open + rel_end + 3;
                    if !cur[after_close..].trim().is_empty() {
                        visible.push('\0');
                    }
                    pos = after_close;
                    continue;
                }
                if let Some((close_idx, close_end)) = find_inline_comment_close(&lines, cur_idx + 1)
                {
                    out.push((current_line_no, visible));
                    visible = String::new();
                    cur_idx = close_idx;
                    current_line_no = close_idx + 1;
                    pos = close_end + 3;
                    if !lines[cur_idx][pos..].trim().is_empty() {
                        visible.push('\0');
                    }
                    continue;
                }
                visible.push_str("<!--");
                pos = after_open;
                continue;
            }
            let ch = cur[pos..].chars().next().unwrap();
            visible.push(ch);
            pos += ch.len_utf8();
        }
    }
    out
}

fn slug(heading: &str) -> String {
    heading
        .trim()
        .trim_start_matches('#')
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

fn heading_level(line: &str) -> Option<usize> {
    let rest_after_indent = strip_up_to_3_spaces(line)?;
    let rest = rest_after_indent.trim_start_matches('#');
    let hashes = rest_after_indent.len() - rest.len();
    if (1..=6).contains(&hashes) && (rest.is_empty() || rest.starts_with([' ', '\t'])) {
        Some(hashes)
    } else {
        None
    }
}

fn has_real_heading(doc: &str, expected_heading: &str, expected_anchor: &str) -> bool {
    let mut ids = BTreeSet::new();
    for (_, line) in prose_lines(doc) {
        if heading_level(&line).is_none() {
            continue;
        }
        let base = slug(&line);
        let id = if ids.insert(base.clone()) {
            base
        } else {
            let mut n = 1;
            loop {
                let candidate = format!("{base}-{n}");
                if ids.insert(candidate.clone()) {
                    break candidate;
                }
                n += 1;
            }
        };
        if line.trim() == expected_heading && id == expected_anchor {
            return true;
        }
    }
    false
}

fn comparing_counts_section(doc: &str) -> Result<Vec<(usize, String)>, String> {
    let mut section = Vec::new();
    let mut in_section = false;
    let mut count = 0usize;
    for (line_no, line) in prose_lines(doc) {
        if heading_level(&line) == Some(2) && line.trim() == "## Comparing counts" {
            count += 1;
            in_section = true;
            continue;
        }
        if in_section {
            if heading_level(&line).is_some_and(|level| level <= 2) {
                in_section = false;
            } else {
                section.push((line_no, line));
            }
        }
    }
    if count != 1 {
        return Err(format!(
            "expected exactly one '## Comparing counts' section, found {count}"
        ));
    }
    Ok(section)
}

fn parse_bullet_label_link(line: &str) -> Option<(&str, &str)> {
    let rest = strip_up_to_3_spaces(line)?;
    let mut chars = rest.chars();
    let marker = chars.next()?;
    if !matches!(marker, '-' | '*' | '+') {
        return None;
    }
    let after_marker = chars.as_str();
    let rest = after_marker
        .strip_prefix(' ')
        .or_else(|| after_marker.strip_prefix('\t'))?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("**").unwrap_or(rest);
    let rest = rest.strip_prefix('[')?;
    let (label, after_label) = rest.split_once("](")?;
    let (dest, after_dest) = after_label.split_once(')')?;
    let after_dest = after_dest.strip_prefix("**").unwrap_or(after_dest);
    if label.is_empty()
        || dest.is_empty()
        || label.contains('\0')
        || dest.contains('\0')
        || !(after_dest.is_empty() || after_dest.starts_with(':') || after_dest.starts_with(' '))
    {
        return None;
    }
    Some((label, dest))
}

fn verify_output_guide(
    report_format: &str,
    versions: &str,
    stats: &str,
    statusline: &str,
) -> Result<(), String> {
    let section = comparing_counts_section(report_format)?;
    let mut labels = BTreeMap::new();
    for (line_no, line) in &section {
        if let Some((label, dest)) = parse_bullet_label_link(line)
            && labels.insert(label, (*line_no, dest)).is_some()
        {
            return Err(format!(
                "line {line_no}: duplicate label in Comparing counts: {label}"
            ));
        }
    }
    let expected = targets(versions, stats, statusline);
    if labels.len() != expected.len() {
        return Err(format!(
            "expected {} labeled bullets in Comparing counts, found {}",
            expected.len(),
            labels.len()
        ));
    }
    for target in expected {
        let Some(&(line_no, actual_dest)) = labels.get(target.label) else {
            return Err(format!(
                "missing label in Comparing counts: {}",
                target.label
            ));
        };
        let expected_dest = format!("{}#{}", target.file, target.anchor);
        if actual_dest != expected_dest {
            return Err(format!(
                "line {line_no}: label '{}' points to '{actual_dest}', expected '{expected_dest}'",
                target.label
            ));
        }
        if !has_real_heading(target.doc, target.heading, target.anchor) {
            return Err(format!(
                "target '{}' is missing real heading '{}' (#{})",
                target.file, target.heading, target.anchor
            ));
        }
    }
    Ok(())
}

fn destinations_as_membership_only(report_format: &str) -> BTreeSet<String> {
    comparing_counts_section(report_format)
        .unwrap()
        .iter()
        .filter_map(|(_, line)| parse_bullet_label_link(line))
        .map(|(_, dest)| dest.to_owned())
        .collect()
}

fn unscoped_label_map(report_format: &str) -> BTreeMap<String, String> {
    prose_lines(report_format)
        .iter()
        .filter_map(|(_, line)| parse_bullet_label_link(line))
        .map(|(label, dest)| (label.to_owned(), dest.to_owned()))
        .collect()
}

#[test]
fn output_guide_destinations() {
    if let Err(err) = verify_output_guide(REPORT_FORMAT, VERSIONS, STATS, STATUSLINE) {
        panic!("{err}");
    }
}

#[test]
fn output_guide_accepts_rewording() {
    let reworded = "\
# Reading an analysis report

Introductory prose can be freely edited without breaking link verification.

## Comparing counts

Reworded summary sentence before the reordered list:

- [Statusline](statusline.md#output-format): completely reworded statusline explanation.
- [Project report](versions.md#project-report): completely reworded project report explanation.
- [Statistics](stats.md#shared-route): completely reworded statistics explanation.

## Task states

Unrelated section prose can also change.
";
    if let Err(err) = verify_output_guide(reworded, VERSIONS, STATS, STATUSLINE) {
        panic!("rewording should be accepted: {err}");
    }
}

#[test]
fn output_guide_accepts_harmless_comments_and_longer_fence() {
    let with_comment_and_fence = "\
# Reading an analysis report

<!-- single-line harmless note -->

````markdown
```
- [Statistics](stats.md#wrong): example inside a longer fence
```
````

<!--
multi-line harmless note
near the section
-->

## Comparing counts

- [Project report](versions.md#project-report): project report summary.
- [Statistics](stats.md#shared-route): statistics summary.
- [Statusline](statusline.md#output-format): statusline summary.

## Task states
";
    let stats_with_comment_and_fence =
        format!("<!-- harmless comment -->\n\n````md\n```\n## Other\n```\n````\n\n{STATS}");
    if let Err(err) = verify_output_guide(
        with_comment_and_fence,
        VERSIONS,
        &stats_with_comment_and_fence,
        STATUSLINE,
    ) {
        panic!("harmless comment and longer fence near section should be accepted: {err}");
    }
}

#[test]
fn output_guide_rejects_drift() {
    let expected_dests = BTreeSet::from([
        "versions.md#project-report".to_owned(),
        "stats.md#shared-route".to_owned(),
        "statusline.md#output-format".to_owned(),
    ]);

    // 1. Swapped destinations: membership alone misses the swap, paired check rejects it.
    let swapped = REPORT_FORMAT
        .replace("stats.md#shared-route", "__SWAP_TMP__")
        .replace("statusline.md#output-format", "stats.md#shared-route")
        .replace("__SWAP_TMP__", "statusline.md#output-format");
    assert_eq!(destinations_as_membership_only(&swapped), expected_dests);
    assert!(
        verify_output_guide(&swapped, VERSIONS, STATS, STATUSLINE).is_err(),
        "swapped destinations must be rejected"
    );

    // 2. Valid but different heading in the target file.
    assert!(has_real_heading(VERSIONS, "## Deep report", "deep-report"));
    let different_heading =
        REPORT_FORMAT.replace("versions.md#project-report", "versions.md#deep-report");
    assert_ne!(different_heading, REPORT_FORMAT);
    assert!(
        verify_output_guide(&different_heading, VERSIONS, STATS, STATUSLINE).is_err(),
        "valid but different heading must be rejected"
    );

    // 3. Duplicated label inside the Comparing counts subsection.
    let stats_line = REPORT_FORMAT
        .lines()
        .find(|line| line.contains("[Statistics](stats.md#shared-route)"))
        .expect("Statistics bullet must exist");
    let duplicated = REPORT_FORMAT.replace(stats_line, &format!("{stats_line}\n{stats_line}"));
    assert!(
        verify_output_guide(&duplicated, VERSIONS, STATS, STATUSLINE).is_err(),
        "duplicated label must be rejected"
    );

    // 4. Missing bullet in Comparing counts with an unrelated copy elsewhere:
    // unscoped searching misses the defect, scoped subsection verification rejects it.
    let statusline_line = REPORT_FORMAT
        .lines()
        .find(|line| line.contains("[Statusline](statusline.md#output-format)"))
        .expect("Statusline bullet must exist");
    let misplaced = format!(
        "{}\n\n{}\n",
        REPORT_FORMAT.replacen(&format!("{statusline_line}\n"), "", 1),
        statusline_line
    );
    let unscoped = unscoped_label_map(&misplaced);
    assert_eq!(
        unscoped,
        BTreeMap::from([
            (
                "Project report".to_owned(),
                "versions.md#project-report".to_owned(),
            ),
            ("Statistics".to_owned(), "stats.md#shared-route".to_owned()),
            (
                "Statusline".to_owned(),
                "statusline.md#output-format".to_owned(),
            ),
        ])
    );
    assert!(
        verify_output_guide(&misplaced, VERSIONS, STATS, STATUSLINE).is_err(),
        "missing bullet with unrelated copy elsewhere must be rejected"
    );

    // 5. Target heading present only inside a code fence.
    let fenced_stats = STATS.replacen("## Shared route", "```md\n## Shared route\n```", 1);
    assert!(fenced_stats.contains("## Shared route"));
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &fenced_stats, STATUSLINE).is_err(),
        "heading inside a code fence must be rejected"
    );

    // 6. Statistics bullet inside a single-line HTML comment.
    let commented_stats_bullet_inline =
        REPORT_FORMAT.replacen(stats_line, &format!("<!-- {stats_line} -->"), 1);
    assert!(
        verify_output_guide(&commented_stats_bullet_inline, VERSIONS, STATS, STATUSLINE).is_err(),
        "Statistics bullet in a single-line HTML comment must be rejected"
    );

    // 7. Statistics bullet inside a multi-line HTML comment.
    let commented_stats_bullet_multiline =
        REPORT_FORMAT.replacen(stats_line, &format!("<!--\n{stats_line}\n-->"), 1);
    assert!(
        verify_output_guide(
            &commented_stats_bullet_multiline,
            VERSIONS,
            STATS,
            STATUSLINE,
        )
        .is_err(),
        "Statistics bullet in a multi-line HTML comment must be rejected"
    );

    // 8. Whole Comparing counts section inside a multi-line HTML comment.
    let commented_section = REPORT_FORMAT
        .replacen("## Comparing counts", "<!--\n## Comparing counts", 1)
        .replacen("\n## Task states", "\n-->\n\n## Task states", 1);
    assert!(
        verify_output_guide(&commented_section, VERSIONS, STATS, STATUSLINE).is_err(),
        "whole Comparing counts section in an HTML comment must be rejected"
    );

    // 9. Target heading inside a single-line or multi-line HTML comment.
    let commented_heading_inline = STATS.replacen("## Shared route", "<!-- ## Shared route -->", 1);
    assert!(
        verify_output_guide(
            REPORT_FORMAT,
            VERSIONS,
            &commented_heading_inline,
            STATUSLINE
        )
        .is_err(),
        "target heading in a single-line HTML comment must be rejected"
    );
    let commented_heading_multiline =
        STATS.replacen("## Shared route", "<!--\n## Shared route\n-->", 1);
    assert!(
        verify_output_guide(
            REPORT_FORMAT,
            VERSIONS,
            &commented_heading_multiline,
            STATUSLINE,
        )
        .is_err(),
        "target heading in a multi-line HTML comment must be rejected"
    );

    // 10. Four-backtick fence not closed by three backticks.
    let four_backtick_fenced_stats =
        STATS.replacen("## Shared route", "````md\n```\n## Shared route\n````", 1);
    assert!(
        verify_output_guide(
            REPORT_FORMAT,
            VERSIONS,
            &four_backtick_fenced_stats,
            STATUSLINE,
        )
        .is_err(),
        "three backticks must not close a four-backtick fence"
    );

    // 11. Tilde fence not closed by a line with trailing non-whitespace (~~~rust).
    let tilde_fenced_stats =
        STATS.replacen("## Shared route", "~~~\n~~~rust\n## Shared route\n~~~", 1);
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &tilde_fenced_stats, STATUSLINE).is_err(),
        "~~~rust must not close a tilde fence"
    );

    // 12. Level-1 heading before the bullet list ends the Comparing counts section.
    let level1_interrupted = REPORT_FORMAT.replacen(
        "- [Project report](versions.md#project-report)",
        "# Other\n\n- [Project report](versions.md#project-report)",
        1,
    );
    assert_ne!(level1_interrupted, REPORT_FORMAT);
    assert!(
        verify_output_guide(&level1_interrupted, VERSIONS, STATS, STATUSLINE).is_err(),
        "level-1 heading before the bullet list must end Comparing counts"
    );
}

#[test]
fn output_guide_inline_code_comment_marker() {
    // Accepted: valid list below single-backtick or double-backtick inline code containing `<!--`.
    for note in ["See `<!--`.", "See ``<!--``."] {
        let with_note = REPORT_FORMAT.replacen(
            "## Comparing counts\n",
            &format!("## Comparing counts\n\n{note}\n"),
            1,
        );
        assert!(
            verify_output_guide(&with_note, VERSIONS, STATS, STATUSLINE).is_ok(),
            "valid list below '{note}' must be accepted"
        );

        // Rejected: conflicting second Statistics bullet below the inline code must still be seen.
        let conflicting = with_note.replacen(
            "\n## Task states",
            "\n- [Statistics](stats.md#wrong): conflicting bullet.\n\n## Task states",
            1,
        );
        assert!(
            verify_output_guide(&conflicting, VERSIONS, STATS, STATUSLINE).is_err(),
            "conflicting bullet below '{note}' must be rejected"
        );
    }

    // Rule 5: inline `<!--` does not cross paragraph boundaries (blank line, list item, heading, fence, or start-of-line `<!--`).
    let unclosed_before_list = REPORT_FORMAT
        .replacen(
            "Saved outputs reuse field names across formats, so reconcile them by format:\n\n",
            "Saved outputs reuse field names across formats: <!--\n",
            1,
        )
        .replacen("\n## Task states", "\n-->\n\n## Task states", 1);
    assert!(
        verify_output_guide(&unclosed_before_list, VERSIONS, STATS, STATUSLINE).is_ok(),
        "valid list directly after inline 'Text <!--' must be accepted even if '-->' appears later"
    );
    let conflicting_after_inline_open = REPORT_FORMAT.replacen(
        "\n## Task states",
        "\nText <!--\n- [Statistics](stats.md#wrong): conflicting bullet.\n-->\n\n## Task states",
        1,
    );
    assert!(
        verify_output_guide(&conflicting_after_inline_open, VERSIONS, STATS, STATUSLINE).is_err(),
        "conflicting Statistics bullet directly after 'Text <!--' must be rejected as duplicate"
    );
    let heading_after_inline_open =
        STATS.replacen("\n## Shared route", "\nText <!--\n## Shared route\n-->", 1);
    assert!(
        verify_output_guide(
            REPORT_FORMAT,
            VERSIONS,
            &heading_after_inline_open,
            STATUSLINE
        )
        .is_ok(),
        "heading directly after 'Text <!--' must remain visible"
    );

    // Rule 5: an inline comment that genuinely spans two lines of the same paragraph hides its body.
    let two_line_paragraph_comment = REPORT_FORMAT.replacen(
        "by format:",
        "by format: <!-- comment starts on line one\nand ends on line two -->",
        1,
    );
    assert!(
        verify_output_guide(&two_line_paragraph_comment, VERSIONS, STATS, STATUSLINE).is_ok(),
        "valid two-line inline comment inside one paragraph must be accepted"
    );
    let two_line_paragraph_hides_bullet = REPORT_FORMAT.replacen(
        &format!(
            "\n{}",
            REPORT_FORMAT
                .lines()
                .find(|l| l.contains("[Statistics](stats.md#shared-route)"))
                .unwrap()
        ),
        " <!-- comment starts\ncontinuing line -->",
        1,
    );
    assert!(
        verify_output_guide(
            &two_line_paragraph_hides_bullet,
            VERSIONS,
            STATS,
            STATUSLINE
        )
        .is_err(),
        "two-line inline comment inside a paragraph that removes a required bullet must be rejected"
    );
}

#[test]
fn output_guide_no_joining_across_comments() {
    // Rejected: comment between `]` and `(` must not join into a valid link.
    let split_link = REPORT_FORMAT.replacen(
        "[Statistics](stats.md#shared-route)",
        "[Statistics]<!-- -->(stats.md#shared-route)",
        1,
    );
    assert_ne!(split_link, REPORT_FORMAT);
    assert!(
        verify_output_guide(&split_link, VERSIONS, STATS, STATUSLINE).is_err(),
        "comment between ] and ( must not be joined"
    );

    // Rejected: comment between the two `#` of `## Shared route` must not join into a heading.
    let split_heading = STATS.replacen("## Shared route", "#<!-- --># Shared route", 1);
    assert_ne!(split_heading, STATS);
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &split_heading, STATUSLINE).is_err(),
        "comment between # and # must not be joined"
    );

    // Rejected: comment splitting a list marker from its space must not join into a list item.
    let split_marker = REPORT_FORMAT.replacen(
        "- [Statistics](stats.md#shared-route)",
        "-<!-- --> [Statistics](stats.md#shared-route)",
        1,
    );
    assert!(
        verify_output_guide(&split_marker, VERSIONS, STATS, STATUSLINE).is_err(),
        "comment inside list marker must not be joined"
    );

    // Accepted: harmless comment at the end of a heading, list item, or sentence stays valid.
    let trailing_comments_rf = REPORT_FORMAT
        .replacen(
            "## Comparing counts",
            "## Comparing counts <!-- note -->",
            1,
        )
        .replacen("by format:", "by format: <!-- note -->", 1)
        .replacen("than `unmatched`.", "than `unmatched`. <!-- note -->", 1);
    let trailing_comments_stats =
        STATS.replacen("## Shared route", "## Shared route <!-- note -->", 1);
    assert!(
        verify_output_guide(
            &trailing_comments_rf,
            VERSIONS,
            &trailing_comments_stats,
            STATUSLINE,
        )
        .is_ok(),
        "trailing comments at end of heading, list item, or sentence must be accepted"
    );
}

#[test]
fn output_guide_indentation_limits() {
    // Rejected: heading after a blank line with 4 leading spaces or a leading tab.
    let indented_heading_4 = STATS.replacen("\n## Shared route", "\n    ## Shared route", 1);
    assert_ne!(indented_heading_4, STATS);
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &indented_heading_4, STATUSLINE).is_err(),
        "heading with 4 leading spaces must be rejected"
    );
    let indented_heading_tab = STATS.replacen("\n## Shared route", "\n\t## Shared route", 1);
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &indented_heading_tab, STATUSLINE).is_err(),
        "heading with leading tab must be rejected"
    );

    // Rejected: first list entry after a blank line with 4 leading spaces or a leading tab.
    let indented_bullet_4 = REPORT_FORMAT.replacen(
        "\n- [Project report](versions.md#project-report)",
        "\n    - [Project report](versions.md#project-report)",
        1,
    );
    assert_ne!(indented_bullet_4, REPORT_FORMAT);
    assert!(
        verify_output_guide(&indented_bullet_4, VERSIONS, STATS, STATUSLINE).is_err(),
        "first list entry after blank line with 4 leading spaces must be rejected"
    );
    let indented_bullet_tab = REPORT_FORMAT.replacen(
        "\n- [Project report](versions.md#project-report)",
        "\n\t- [Project report](versions.md#project-report)",
        1,
    );
    assert!(
        verify_output_guide(&indented_bullet_tab, VERSIONS, STATS, STATUSLINE).is_err(),
        "first list entry after blank line with leading tab must be rejected"
    );

    // Rejected: closing fence with 4 leading spaces does not close the fence.
    let indented_close_fence = STATS.replacen(
        "## Shared route",
        "```md\nexample\n    ```\n\n## Shared route",
        1,
    );
    assert!(
        verify_output_guide(REPORT_FORMAT, VERSIONS, &indented_close_fence, STATUSLINE).is_err(),
        "closing fence with 4 leading spaces must not close a fence"
    );

    // Accepted: heading, first list entry, and closing fence with 3 leading spaces.
    let three_space_rf = REPORT_FORMAT.replacen(
        "\n- [Project report](versions.md#project-report)",
        "\n   - [Project report](versions.md#project-report)",
        1,
    );
    let three_space_stats = STATS.replacen(
        "\n## Shared route",
        "\n```md\nexample\n   ```\n\n   ## Shared route",
        1,
    );
    assert!(
        verify_output_guide(&three_space_rf, VERSIONS, &three_space_stats, STATUSLINE).is_ok(),
        "3 leading spaces on heading, first list entry, and closing fence must be accepted"
    );

    // Rejected: 4-space indented `<!--` after a blank line is indented code, so a following
    // conflicting Statistics bullet stays visible and is rejected as a duplicate.
    let indented_comment_4 = REPORT_FORMAT.replacen(
        "by format:\n\n",
        "by format:\n\n    <!--\n\n- [Statistics](stats.md#wrong): x\n\n-->\n\n",
        1,
    );
    assert!(
        verify_output_guide(&indented_comment_4, VERSIONS, STATS, STATUSLINE).is_err(),
        "4-space indented <!-- must not hide a conflicting Statistics bullet"
    );

    // Accepted: the same opener with 3 leading spaces hides the conflicting bullet.
    let indented_comment_3 = REPORT_FORMAT.replacen(
        "by format:\n\n",
        "by format:\n\n   <!--\n\n- [Statistics](stats.md#wrong): x\n\n-->\n\n",
        1,
    );
    assert!(
        verify_output_guide(&indented_comment_3, VERSIONS, STATS, STATUSLINE).is_ok(),
        "3-space indented <!-- must hide the commented bullet"
    );
}

#[test]
fn output_guide_all_list_markers() {
    // Rejected: second conflicting Statistics bullet with +, *, or - marker.
    for marker in ['+', '*', '-'] {
        let conflicting = REPORT_FORMAT.replacen(
            "\n## Task states",
            &format!(
                "\n{marker} [Statistics](stats.md#other): conflicting bullet.\n\n## Task states"
            ),
            1,
        );
        assert!(
            verify_output_guide(&conflicting, VERSIONS, STATS, STATUSLINE).is_err(),
            "conflicting second Statistics bullet with '{marker}' marker must be rejected"
        );
    }

    // Accepted: reordered list with unique labels using all three markers (+, *, -).
    let mixed_markers = "\
# Reading an analysis report

## Comparing counts

+ [Statusline](statusline.md#output-format): statusline summary.
* [Project report](versions.md#project-report): project report summary.
- [Statistics](stats.md#shared-route): statistics summary.

## Task states
";
    assert!(
        verify_output_guide(mixed_markers, VERSIONS, STATS, STATUSLINE).is_ok(),
        "reordered list with unique labels across +, *, - markers must be accepted"
    );
}
