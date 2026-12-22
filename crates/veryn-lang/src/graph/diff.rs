//! A deterministic line diff.

use super::{Hunk, count};
use std::{collections::BTreeMap, ops::Range};

const CONTEXT: usize = 3;
/// Edits searched for a shortest script. Beyond it the differing middle is replaced as
/// a whole, which is still a correct diff.
const MAX_EDITS: usize = 1_000;
const NO_NEWLINE: &str = "\\ No newline at end of file";

/// The changed lines with context, and whether all of them fit into `limit` lines.
pub(super) fn hunks(base: &str, head: &str, limit: usize) -> (Vec<Hunk>, bool) {
    let a: Vec<&str> = base.split_inclusive('\n').collect();
    let b: Vec<&str> = head.split_inclusive('\n').collect();
    let mut hunks = Vec::new();
    let mut room = limit;
    for group in groups(&gaps(&a, &b), a.len()) {
        if !emit(&a, &b, &group, &mut room, &mut hunks) {
            return (hunks, false);
        }
    }
    (hunks, true)
}

/// Lines `base` are replaced by lines `head`. One of the two can be empty.
#[derive(Clone)]
struct Gap {
    base: Range<usize>,
    head: Range<usize>,
}

/// Gaps that share context, with the context around them.
struct Group {
    base: Range<usize>,
    gaps: Vec<Gap>,
}

fn groups(gaps: &[Gap], a_len: usize) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for gap in gaps {
        let start = gap.base.start.saturating_sub(CONTEXT);
        let end = (gap.base.end + CONTEXT).min(a_len);
        match groups.last_mut() {
            Some(last) if start <= last.base.end => {
                last.base.end = end;
                last.gaps.push(gap.clone());
            }
            _ => groups.push(Group {
                base: start..end,
                gaps: vec![gap.clone()],
            }),
        }
    }
    groups
}

fn push(lines: &mut Vec<String>, sign: char, line: &str) {
    match line.strip_suffix('\n') {
        Some(text) => lines.push(format!("{sign}{text}")),
        None => {
            lines.push(format!("{sign}{line}"));
            lines.push(NO_NEWLINE.to_owned());
        }
    }
}

/// Appends one hunk. False if `room` ended before the group did.
fn emit(a: &[&str], b: &[&str], group: &Group, room: &mut usize, out: &mut Vec<Hunk>) -> bool {
    let Some(first) = group.gaps.first() else {
        return true;
    };
    let base_from = group.base.start;
    let head_from = first.head.start - (first.base.start - base_from);
    let mut script = Vec::new();
    let mut at = base_from;
    for gap in &group.gaps {
        script.extend(a[at..gap.base.start].iter().map(|line| (' ', *line)));
        script.extend(a[gap.base.clone()].iter().map(|line| ('-', *line)));
        script.extend(b[gap.head.clone()].iter().map(|line| ('+', *line)));
        at = gap.base.end;
    }
    script.extend(a[at..group.base.end].iter().map(|line| (' ', *line)));
    let fits = script.len() <= *room;
    script.truncate(*room);
    *room -= script.len();
    if script.is_empty() {
        return fits;
    }
    let mut lines = Vec::with_capacity(script.len());
    let (mut base_lines, mut head_lines) = (0, 0);
    for (sign, line) in script {
        base_lines += usize::from(sign != '+');
        head_lines += usize::from(sign != '-');
        push(&mut lines, sign, line);
    }
    let start = |from: usize, lines: usize| count(from + usize::from(lines > 0));
    out.push(Hunk {
        base_lines: count(base_lines),
        base_start: start(base_from, base_lines),
        head_lines: count(head_lines),
        head_start: start(head_from, head_lines),
        lines,
    });
    fits
}

fn gaps(a: &[&str], b: &[&str]) -> Vec<Gap> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a_end, b_end) = (a.len() - suffix, b.len() - suffix);
    // Compare numbers instead of text.
    let mut known = BTreeMap::new();
    let mut number = |line| {
        let next = known.len();
        *known.entry(line).or_insert(next)
    };
    let x: Vec<usize> = a[prefix..a_end].iter().map(|line| number(*line)).collect();
    let y: Vec<usize> = b[prefix..b_end].iter().map(|line| number(*line)).collect();
    let mut gaps = Vec::new();
    let (mut i, mut j) = (0, 0);
    let end = (x.len(), y.len());
    for (p, q) in matches(&x, &y).into_iter().chain([end]) {
        if p > i || q > j {
            gaps.push(Gap {
                base: prefix + i..prefix + p,
                head: prefix + j..prefix + q,
            });
        }
        (i, j) = (p + 1, q + 1);
    }
    gaps
}

/// Pairs of equal lines on a shortest edit script (Myers, 1986), in order.
fn matches(x: &[usize], y: &[usize]) -> Vec<(usize, usize)> {
    if x.is_empty() || y.is_empty() {
        return vec![];
    }
    let most = (x.len() + y.len()).min(MAX_EDITS);
    // furthest[most + 1 + k] is the furthest line of x on diagonal k = i - j.
    let mut furthest = vec![0usize; 2 * most + 3];
    let mut trace = Vec::new();
    for d in 0..=most {
        // Diagonals -(d + 1) to d + 1, all that this round reads.
        trace.push(furthest[most - d..=most + 2 + d].to_vec());
        for step in 0..=d {
            // k = 2 * step - d
            let slot = most + 1 + 2 * step - d;
            let mut i = if inserts(&furthest, slot, step, d) {
                furthest[slot + 1]
            } else {
                furthest[slot - 1] + 1
            };
            let mut j = i + d - 2 * step;
            while i < x.len() && j < y.len() && x[i] == y[j] {
                i += 1;
                j += 1;
            }
            furthest[slot] = i;
            if i >= x.len() && j >= y.len() {
                return backtrack(&trace, x.len(), y.len());
            }
        }
    }
    vec![]
}

/// Whether the path to diagonal number `step` of round `d` ends with an inserted line.
fn inserts(furthest: &[usize], slot: usize, step: usize, d: usize) -> bool {
    step == 0 || (step != d && furthest[slot - 1] < furthest[slot + 1])
}

/// `trace[d]` holds the diagonals `-(d + 1)..=d + 1` as they were before round `d`.
fn backtrack(trace: &[Vec<usize>], mut i: usize, mut j: usize) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (d, row) in trace.iter().enumerate().rev() {
        let (from_i, from_j) = if d == 0 {
            (0, 0)
        } else {
            let step = (i + d - j) / 2;
            let slot = 2 * step + 1;
            if inserts(row, slot, step, d) {
                let from = row[slot + 1];
                (from, from + d - 1 - 2 * step)
            } else {
                let from = row[slot - 1];
                (from, from + d + 1 - 2 * step)
            }
        };
        while i > from_i && j > from_j {
            i -= 1;
            j -= 1;
            pairs.push((i, j));
        }
        (i, j) = (from_i, from_j);
    }
    pairs.reverse();
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies hunks to `base`, as a reader of the diff would.
    fn apply(base: &str, hunks: &[Hunk]) -> String {
        let lines: Vec<&str> = base.split_inclusive('\n').collect();
        let (mut out, mut at) = (String::new(), 0);
        for hunk in hunks {
            let from = hunk.base_start as usize - usize::from(hunk.base_lines > 0);
            out.extend(lines[at..from].iter().copied());
            at = from;
            for (i, line) in hunk.lines.iter().enumerate() {
                if line == NO_NEWLINE {
                    continue;
                }
                let (sign, text) = line.split_at(1);
                let last = hunk.lines.get(i + 1).is_some_and(|next| next == NO_NEWLINE);
                let text = format!("{text}{}", if last { "" } else { "\n" });
                if sign != "+" {
                    assert_eq!(lines[at], text);
                    at += 1;
                }
                if sign != "-" {
                    out.push_str(&text);
                }
            }
        }
        out.extend(lines[at..].iter().copied());
        out
    }

    #[test]
    fn every_short_pair_of_texts_round_trips() {
        let mut texts = vec![String::new()];
        for len in 1..=5u32 {
            for n in 0..3u32.pow(len) {
                let mut text: String = (0..len)
                    .map(|i| ["a\n", "b\n", "c\n"][(n / 3u32.pow(i) % 3) as usize])
                    .collect();
                texts.push(text.clone());
                if len < 4 {
                    text.pop();
                    texts.push(text);
                }
            }
        }
        for a in &texts {
            for b in &texts {
                let (hunks, complete) = hunks(a, b, 400);
                assert!(complete);
                assert_eq!(&apply(a, &hunks), b, "{a:?} to {b:?}");
                assert_eq!(hunks.is_empty(), a == b);
            }
        }
    }

    #[test]
    fn a_rewrite_beyond_the_search_is_still_correct() {
        let text = |from: usize| (from..from + 1_500).map(|n| format!("{n}\n")).collect();
        let (a, b): (String, String) = (text(0), text(10_000));
        let (hunks, complete) = hunks(&a, &b, 5_000);
        assert!(complete);
        assert_eq!(apply(&a, &hunks), b);
    }
}
