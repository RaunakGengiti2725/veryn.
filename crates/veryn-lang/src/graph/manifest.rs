//! The entries of a TOML manifest that decide where a package name leads.
//!
//! This is not a TOML reader. A form it does not know leaves the entry out,
//! and an import through it is then reported as unknown.

#[derive(Debug, Clone, Default)]
pub(super) struct Manifest {
    /// Section, key and value, in the order of the file.
    pub entries: Vec<(String, String, String)>,
}

impl Manifest {
    pub fn read(source: &str) -> Self {
        let mut out = Self::default();
        let mut section = String::new();
        let mut lines = source.lines();
        while let Some(line) = lines.next() {
            let mut line = uncommented(line).trim().to_owned();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim_matches(['[', ']', ' ']).replace(['"', '\''], "");
                continue;
            }
            // A value over several lines ends when its brackets are closed.
            let mut depth = nesting(&line);
            while depth > 0 {
                let Some(more) = lines.next() else { break };
                let more = uncommented(more).trim();
                depth += nesting(more);
                line.push(' ');
                line.push_str(more);
            }
            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim().replace(['"', '\''], "");
                out.entries
                    .push((section.clone(), key, value.trim().to_owned()));
            }
        }
        out
    }

    pub fn get(&self, section: &str, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(s, k, _)| s == section && k == key)
            .and_then(|(_, _, v)| string(v))
    }
}

fn uncommented(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if c == '#' => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Opened minus closed brackets outside of quotes.
fn nesting(line: &str) -> i64 {
    let (mut depth, mut quote) = (0, None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if matches!(c, '[' | '{') => depth += 1,
            None if matches!(c, ']' | '}') => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// The pairs of an inline table.
pub(super) fn split(table: &str) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0, None, 0);
    let mut out = Vec::new();
    for (i, c) in table.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if matches!(c, '[' | '{') => depth += 1,
            None if matches!(c, ']' | '}') => depth -= 1,
            None if c == ',' && depth == 0 => {
                out.push(&table[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&table[start..]);
    out
}

pub(super) fn string(value: &str) -> Option<String> {
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = value.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(['\\', quote])).then(|| inner.to_owned())
}
