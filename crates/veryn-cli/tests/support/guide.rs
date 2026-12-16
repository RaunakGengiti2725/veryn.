//! Read visible Markdown paragraphs, table rows and examples from the CLI guides.
#![allow(dead_code, reason = "Each guide test uses only the readers it needs.")]

use std::{fs, path::Path};

/// Columns of leading whitespace. A tab advances to the next multiple of four.
pub(crate) fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .fold(0, |width, c| {
            if c == '\t' {
                width / 4 * 4 + 4
            } else {
                width + 1
            }
        })
}

/// Removes closed HTML comments from the text of one paragraph.
pub(crate) fn without_comments(paragraph: &str) -> String {
    let mut text = paragraph.to_owned();
    while let Some(start) = text.find("<!--") {
        let Some(length) = text[start..].find("-->") else {
            break;
        };
        text.replace_range(start..start + length + 3, "");
    }
    text
}

/// The paragraphs a reader sees below the second-level heading `title`, each
/// joined to one line. Fences, HTML comments and indented code are left out.
pub(crate) fn paragraphs(guide: &str, title: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut fence = None;
    let mut comment = false;
    let mut open = String::new();
    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length)) = fence {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                fence = None;
            }
            continue;
        }
        if comment {
            comment = !text.contains("-->");
            continue;
        }
        if !block && open.is_empty() {
            continue;
        }

        let run = |mark: char| text.chars().take_while(|c| *c == mark).count();
        let opened = if !block {
            None
        } else if run('~') >= 3 {
            Some(('~', run('~')))
        } else if run('`') >= 3 && !text[run('`')..].contains('`') {
            Some(('`', run('`')))
        } else {
            None
        };
        let hidden = block && text.starts_with("<!--");
        let after = &text[run('#')..];
        let hashes = block
            && (1..=6).contains(&run('#'))
            && (after.is_empty() || after.starts_with([' ', '\t']));
        let underline = block
            && !open.is_empty()
            && !text.is_empty()
            && (run('=') == text.len() || run('-') == text.len());
        if !(text.is_empty() || opened.is_some() || hidden || hashes || underline) {
            if !open.is_empty() {
                open.push(' ');
            }
            open.push_str(text);
            continue;
        }

        let paragraph = std::mem::take(&mut open);
        let was_inside = inside;
        if hashes && run('#') <= 2 {
            inside = run('#') == 2 && after.trim() == title;
        } else if underline {
            inside = run('-') > 0 && paragraph == title;
        }
        if was_inside && !underline && !paragraph.is_empty() {
            found.push(without_comments(&paragraph));
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }
    found
}

// Keep table rows separate, each with its line number in the guide as the first
// cell. Expose the example only after its text fence closes.
pub(crate) fn blocks(guide: &str, title: &str) -> Vec<String> {
    let mut body = String::new();
    let mut fence = None;
    let mut comment = false;
    let mut code = Vec::new();
    for (number, line) in guide.lines().enumerate() {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, len, example)) = fence {
            if block && text.len() >= len && text.chars().all(|c| c == mark) {
                if example && code.len() == 1 {
                    body.push_str(&format!("\n\0example: {}\n", code[0]));
                }
                code.clear();
                body.push('\n');
                fence = None;
            } else {
                code.push(line);
            }
            continue;
        }
        if comment || (block && text.starts_with("<!--")) {
            comment = !text.contains("-->");
            body.push('\n');
            continue;
        }
        let len = text.chars().take_while(|c| text.starts_with(*c)).count();
        if block && len >= 3 && text.starts_with(['~', '`']) {
            fence = Some((
                text.chars().next().unwrap(),
                len,
                text[len..].trim() == "text",
            ));
            body.push('\n');
        } else if block && text.starts_with('|') {
            body.push_str(&format!("\n|{number}{text}\n\n"));
        } else if block {
            body.push_str(line);
            body.push('\n');
        } else {
            body.push('\n');
        }
    }
    paragraphs(&body, title)
}

pub(crate) fn hidden(text: &str) -> Vec<String> {
    let code = text
        .lines()
        .map(|l| format!("    {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    vec![
        format!("<!--\n{text}\n-->"),
        code,
        format!("````\n```\n{text}\n````"),
        format!("# Other\n\n{text}"),
        format!("## Other\n\n{text}"),
        format!("Other\n===\n\n{text}"),
        format!("Other\n---\n\n{text}"),
    ]
}

pub(crate) fn backticks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('`') {
        let Some((code, tail)) = after.split_once('`') else {
            break;
        };
        out.push(code);
        rest = tail;
    }
    out
}

pub(crate) mod owned {
    pub(crate) fn backticks(text: &str) -> Vec<String> {
        super::backticks(text)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

pub(crate) fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}
