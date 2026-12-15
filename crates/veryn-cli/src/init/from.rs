//! Offline, verdict-free migration report for `veryn init --from coderabbit|greptile <config>`.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

const MAX_CONFIG_BYTES: u64 = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bot {
    CodeRabbit,
    Greptile,
}

impl Bot {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "coderabbit" => Some(Self::CodeRabbit),
            "greptile" => Some(Self::Greptile),
            _ => None,
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::CodeRabbit => "coderabbit",
            Self::Greptile => "greptile",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::CodeRabbit => "CodeRabbit",
            Self::Greptile => "Greptile",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Filter {
    Include(String),
    Exclude(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Instruction {
    path: String,
    instructions: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Migration {
    bot: Bot,
    config_path: PathBuf,
    filters: Vec<Filter>,
    instructions: Vec<Instruction>,
    not_migrated: BTreeSet<String>,
}

impl Migration {
    pub fn render_block(&self) -> String {
        let mut out = String::new();
        let path_str = self.config_path.to_string_lossy();
        let _ = writeln!(
            out,
            "\n# --- Migrated from {} ({}). Nothing below changes any veryn result. ---",
            self.bot.display_name(),
            q(&path_str),
        );
        out.push_str(
            "# Path filters: veryn has no path filter. It analyzes every source file it can capture and reports what it cannot analyze as Unknown, so excluding paths would hide checks.\n",
        );
        if self.filters.is_empty() {
            out.push_str("#   none\n");
        } else {
            for f in &self.filters {
                match f {
                    Filter::Exclude(glob) => {
                        let _ = writeln!(out, "#   exclude {}", q(glob));
                    }
                    Filter::Include(glob) => {
                        let _ = writeln!(out, "#   include {}", q(glob));
                    }
                }
            }
        }
        out.push_str(
            "# Review instructions: no veryn equivalent yet. veryn checks policy predicates, not prose; to enforce a rule, write it as a guard in policy.toml.\n",
        );
        if self.instructions.is_empty() {
            out.push_str("#   none\n");
        } else {
            for item in &self.instructions {
                let _ = writeln!(out, "#   {}: {}", q(&item.path), q(&item.instructions));
            }
        }
        out.push_str("# Not migrated (no veryn equivalent):\n");
        if self.not_migrated.is_empty() {
            out.push_str("#   none\n");
        } else {
            for name in &self.not_migrated {
                let _ = writeln!(out, "#   {name}");
            }
        }
        out
    }

    pub fn summary_line(&self) -> String {
        format!(
            "Migrated from {}: {} path filters, {} review instructions, {} settings not migrated. None of them changes a veryn result; see the end of policy.draft.toml.\n",
            self.bot.display_name(),
            self.filters.len(),
            self.instructions.len(),
            self.not_migrated.len(),
        )
    }
}

pub fn load(bot: Bot, path: &Path) -> Result<Migration, String> {
    let prefix = format!("{} config", bot.cli_name());
    let meta =
        fs::metadata(path).map_err(|e| format!("{prefix}: cannot read {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "{prefix}: {} is not a regular file",
            path.display()
        ));
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Err(format!(
            "{prefix}: file size {} exceeds limit of {MAX_CONFIG_BYTES} bytes",
            meta.len()
        ));
    }
    let bytes =
        fs::read(path).map_err(|e| format!("{prefix}: cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(format!(
            "{prefix}: file size {} exceeds limit of {MAX_CONFIG_BYTES} bytes",
            bytes.len()
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| format!("{prefix}: file is not valid UTF-8"))?;

    let (filters, instructions, not_migrated) = match bot {
        Bot::CodeRabbit => parse_coderabbit(&text).map_err(|e| format!("{prefix}: {e}"))?,
        Bot::Greptile => parse_greptile(&text).map_err(|e| format!("{prefix}: {e}"))?,
    };

    Ok(Migration {
        bot,
        config_path: path.to_path_buf(),
        filters,
        instructions,
        not_migrated,
    })
}

fn q(s: &str) -> String {
    let json = serde_json::to_string(s).expect("string serialization cannot fail");
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        match ch {
            '\u{0085}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn format_key_segment(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        key.to_owned()
    } else {
        q(key)
    }
}

type ParsedMigration = (Vec<Filter>, Vec<Instruction>, BTreeSet<String>);

fn parse_greptile(text: &str) -> Result<ParsedMigration, String> {
    let val: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let Some(obj) = val.as_object() else {
        return Err("top-level value must be a JSON object".to_owned());
    };
    let mut filters = Vec::new();
    let mut instructions = Vec::new();
    let mut not_migrated = BTreeSet::new();

    for (key, value) in obj {
        match key.as_str() {
            "ignorePatterns" => match value {
                serde_json::Value::String(s) => {
                    for line in s.split('\n') {
                        let line = line.strip_suffix('\r').unwrap_or(line);
                        if !line.is_empty() {
                            filters.push(Filter::Exclude(line.to_owned()));
                        }
                    }
                }
                serde_json::Value::Array(arr) => {
                    for item in arr {
                        let Some(s) = item.as_str() else {
                            return Err(
                                "`ignorePatterns` array must contain only strings".to_owned()
                            );
                        };
                        filters.push(Filter::Exclude(s.to_owned()));
                    }
                }
                _ => {
                    return Err(
                        "`ignorePatterns` must be a string or an array of strings".to_owned()
                    );
                }
            },
            "instructions" => match value {
                serde_json::Value::String(s) => {
                    instructions.push(Instruction {
                        path: "**".to_owned(),
                        instructions: s.clone(),
                    });
                }
                _ => {
                    return Err("`instructions` must be a string".to_owned());
                }
            },
            _ => {
                not_migrated.insert(format_key_segment(key));
            }
        }
    }

    Ok((filters, instructions, not_migrated))
}

fn parse_coderabbit(text: &str) -> Result<ParsedMigration, String> {
    let root = yaml::parse(text)?;
    let yaml::YamlValue::Map(top_entries) = root.kind else {
        return Err(format!(
            "top-level value must be a mapping (line {})",
            root.line
        ));
    };

    let mut filters = Vec::new();
    let mut instructions = Vec::new();
    let mut not_migrated = BTreeSet::new();

    for (key, node) in top_entries {
        if key != "reviews" {
            not_migrated.insert(format_key_segment(&key));
            continue;
        }
        let yaml::YamlValue::Map(review_entries) = node.kind else {
            return Err(format!("`reviews` must be a mapping (line {})", node.line));
        };
        for (rkey, rnode) in review_entries {
            match rkey.as_str() {
                "path_filters" => {
                    let yaml::YamlValue::Seq(items) = rnode.kind else {
                        return Err(format!(
                            "`reviews.path_filters` must be a sequence (line {})",
                            rnode.line
                        ));
                    };
                    for item in items {
                        let yaml::YamlValue::Scalar(s) = item.kind else {
                            return Err(format!(
                                "`reviews.path_filters` items must be strings (line {})",
                                item.line
                            ));
                        };
                        if let Some(rest) = s.strip_prefix('!') {
                            filters.push(Filter::Exclude(rest.to_owned()));
                        } else {
                            filters.push(Filter::Include(s));
                        }
                    }
                }
                "path_instructions" => {
                    let yaml::YamlValue::Seq(items) = rnode.kind else {
                        return Err(format!(
                            "`reviews.path_instructions` must be a sequence (line {})",
                            rnode.line
                        ));
                    };
                    for (idx, item) in items.into_iter().enumerate() {
                        let yaml::YamlValue::Map(fields) = item.kind else {
                            return Err(format!(
                                "`reviews.path_instructions[{idx}]` must be a mapping (line {})",
                                item.line
                            ));
                        };
                        let mut path_val: Option<String> = None;
                        let mut instr_val: Option<String> = None;
                        for (fkey, fnode) in fields {
                            match fkey.as_str() {
                                "path" => {
                                    let yaml::YamlValue::Scalar(s) = fnode.kind else {
                                        return Err(format!(
                                            "`reviews.path_instructions[{idx}].path` must be a string (line {})",
                                            fnode.line
                                        ));
                                    };
                                    path_val = Some(s);
                                }
                                "instructions" => {
                                    let yaml::YamlValue::Scalar(s) = fnode.kind else {
                                        return Err(format!(
                                            "`reviews.path_instructions[{idx}].instructions` must be a string (line {})",
                                            fnode.line
                                        ));
                                    };
                                    instr_val = Some(s);
                                }
                                _ => {
                                    not_migrated.insert(format!(
                                        "reviews.path_instructions[{idx}].{}",
                                        format_key_segment(&fkey)
                                    ));
                                }
                            }
                        }
                        let Some(p) = path_val else {
                            return Err(format!(
                                "`reviews.path_instructions[{idx}]` is missing `path` (line {})",
                                item.line
                            ));
                        };
                        let Some(i) = instr_val else {
                            return Err(format!(
                                "`reviews.path_instructions[{idx}]` is missing `instructions` (line {})",
                                item.line
                            ));
                        };
                        instructions.push(Instruction {
                            path: p,
                            instructions: i,
                        });
                    }
                }
                _ => {
                    not_migrated.insert(format!("reviews.{}", format_key_segment(&rkey)));
                }
            }
        }
    }

    Ok((filters, instructions, not_migrated))
}

mod yaml {
    use std::collections::BTreeSet;

    #[derive(Debug)]
    pub struct Node {
        pub line: usize,
        pub kind: YamlValue,
    }

    #[derive(Debug)]
    pub enum YamlValue {
        Null,
        Scalar(String),
        Seq(Vec<Node>),
        Map(Vec<(String, Node)>),
    }

    struct Line<'a> {
        no: usize,
        raw: &'a str,
        indent: usize,
        trimmed: &'a str,
    }

    struct Parser<'a> {
        lines: Vec<Line<'a>>,
        pos: usize,
    }

    pub fn parse(text: &str) -> Result<Node, String> {
        let mut lines = Vec::new();
        for (idx, raw_line) in text.split('\n').enumerate() {
            let no = idx + 1;
            let raw = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let mut indent = 0usize;
            for b in raw.bytes() {
                match b {
                    b' ' => indent += 1,
                    b'\t' => {
                        return Err(format!("tab indentation is not allowed (line {no})"));
                    }
                    _ => break,
                }
            }
            let trimmed = &raw[indent..];
            lines.push(Line {
                no,
                raw,
                indent,
                trimmed,
            });
        }

        let mut parser = Parser { lines, pos: 0 };
        parser.skip_blank_and_comments();
        if parser.pos >= parser.lines.len() {
            return Err("empty YAML document (line 1)".to_owned());
        }

        if parser.is_doc_start(parser.pos) {
            parser.pos += 1;
            parser.skip_blank_and_comments();
            if parser.pos >= parser.lines.len() {
                return Err("empty YAML document (line 1)".to_owned());
            }
        }

        let root_indent = parser.lines[parser.pos].indent;
        if root_indent != 0 {
            return Err(format!(
                "unexpected indentation at top level (line {})",
                parser.lines[parser.pos].no
            ));
        }
        let node = parser.parse_block(0)?;
        parser.skip_blank_and_comments();
        if parser.pos < parser.lines.len() {
            let line = &parser.lines[parser.pos];
            return Err(format!(
                "unexpected content after document (line {})",
                line.no
            ));
        }
        Ok(node)
    }

    impl<'a> Parser<'a> {
        fn is_blank_or_comment(&self, idx: usize) -> bool {
            let t = self.lines[idx].trimmed;
            t.is_empty() || t.starts_with('#')
        }

        fn skip_blank_and_comments(&mut self) {
            while self.pos < self.lines.len() && self.is_blank_or_comment(self.pos) {
                self.pos += 1;
            }
        }

        fn peek_non_blank(&self) -> Option<usize> {
            let mut i = self.pos;
            while i < self.lines.len() {
                if !self.is_blank_or_comment(i) {
                    return Some(i);
                }
                i += 1;
            }
            None
        }

        fn is_doc_start(&self, idx: usize) -> bool {
            let l = &self.lines[idx];
            if l.indent != 0 {
                return false;
            }
            let s = strip_trailing_comment(l.trimmed);
            s == "---"
        }

        fn is_doc_end(&self, idx: usize) -> bool {
            let l = &self.lines[idx];
            if l.indent != 0 {
                return false;
            }
            let s = strip_trailing_comment(l.trimmed);
            s == "..."
        }

        fn check_doc_markers(&self, idx: usize) -> Result<(), String> {
            let no = self.lines[idx].no;
            if self.is_doc_start(idx) {
                return Err(format!("unexpected document start `---` (line {no})"));
            }
            if self.is_doc_end(idx) {
                return Err(format!(
                    "document end marker `...` is not supported (line {no})"
                ));
            }
            Ok(())
        }

        fn parse_block(&mut self, indent: usize) -> Result<Node, String> {
            self.skip_blank_and_comments();
            let idx = self.pos;
            self.check_doc_markers(idx)?;
            let trimmed = self.lines[idx].trimmed;
            if is_seq_start(trimmed) {
                self.parse_seq(indent)
            } else {
                self.parse_map(indent)
            }
        }

        fn parse_seq(&mut self, indent: usize) -> Result<Node, String> {
            let start_line = self.lines[self.pos].no;
            let mut items = Vec::new();
            loop {
                self.skip_blank_and_comments();
                if self.pos >= self.lines.len() {
                    break;
                }
                let line_indent = self.lines[self.pos].indent;
                if line_indent < indent {
                    break;
                }
                if line_indent > indent {
                    return Err(format!(
                        "unexpected indentation in sequence (line {})",
                        self.lines[self.pos].no
                    ));
                }
                self.check_doc_markers(self.pos)?;
                let trimmed = self.lines[self.pos].trimmed;
                if !is_seq_start(trimmed) {
                    break;
                }
                let item_line = self.lines[self.pos].no;
                let after_dash = &trimmed[1..];
                let ws = after_dash.bytes().take_while(|&b| b == b' ').count();
                let rest = &after_dash[ws..];
                if rest.is_empty() || rest.starts_with('#') {
                    if rest.starts_with('#') && ws == 0 {
                        return Err(format!("invalid sequence item (line {item_line})"));
                    }
                    self.pos += 1;
                    if let Some(next_idx) = self.peek_non_blank() {
                        if self.lines[next_idx].indent > indent {
                            let child_indent = self.lines[next_idx].indent;
                            let child = self.parse_block(child_indent)?;
                            items.push(child);
                        } else {
                            items.push(Node {
                                line: item_line,
                                kind: YamlValue::Null,
                            });
                        }
                    } else {
                        items.push(Node {
                            line: item_line,
                            kind: YamlValue::Null,
                        });
                    }
                    continue;
                }

                let item_col = indent + 1 + ws;
                if rest.starts_with('|') || rest.starts_with('>') {
                    let s = self.parse_block_scalar(rest, indent, item_line)?;
                    items.push(Node {
                        line: item_line,
                        kind: YamlValue::Scalar(s),
                    });
                    continue;
                }

                if looks_like_mapping_entry(rest) {
                    let map_node = self.parse_inline_seq_map(item_col, rest, item_line)?;
                    items.push(map_node);
                    continue;
                }

                let val = parse_inline_value(rest, item_line)?;
                self.pos += 1;
                if let Some(next_idx) = self.peek_non_blank()
                    && self.lines[next_idx].indent > indent
                {
                    return Err(format!(
                        "unexpected indentation or multi-line scalar (line {})",
                        self.lines[next_idx].no
                    ));
                }
                items.push(Node {
                    line: item_line,
                    kind: val,
                });
            }
            Ok(Node {
                line: start_line,
                kind: YamlValue::Seq(items),
            })
        }

        fn parse_inline_seq_map(
            &mut self,
            map_indent: usize,
            first_rest: &'a str,
            first_line: usize,
        ) -> Result<Node, String> {
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            let (k, v) = self.parse_map_entry_from(first_rest, map_indent, first_line)?;
            seen.insert(k.clone());
            entries.push((k, v));

            loop {
                self.skip_blank_and_comments();
                if self.pos >= self.lines.len() {
                    break;
                }
                let line_indent = self.lines[self.pos].indent;
                if line_indent < map_indent {
                    break;
                }
                if line_indent > map_indent {
                    return Err(format!(
                        "unexpected indentation in mapping (line {})",
                        self.lines[self.pos].no
                    ));
                }
                self.check_doc_markers(self.pos)?;
                let line_no = self.lines[self.pos].no;
                let trimmed = self.lines[self.pos].trimmed;
                let (k, v) = self.parse_map_entry_from(trimmed, map_indent, line_no)?;
                if !seen.insert(k.clone()) {
                    return Err(format!("duplicate key `{k}` (line {line_no})"));
                }
                entries.push((k, v));
            }

            Ok(Node {
                line: first_line,
                kind: YamlValue::Map(entries),
            })
        }

        fn parse_map(&mut self, indent: usize) -> Result<Node, String> {
            let start_line = self.lines[self.pos].no;
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            loop {
                self.skip_blank_and_comments();
                if self.pos >= self.lines.len() {
                    break;
                }
                let line_indent = self.lines[self.pos].indent;
                if line_indent < indent {
                    break;
                }
                if line_indent > indent {
                    return Err(format!(
                        "unexpected indentation in mapping (line {})",
                        self.lines[self.pos].no
                    ));
                }
                self.check_doc_markers(self.pos)?;
                let line_no = self.lines[self.pos].no;
                let trimmed = self.lines[self.pos].trimmed;
                if is_seq_start(trimmed) {
                    return Err(format!(
                        "unexpected sequence item in mapping (line {line_no})"
                    ));
                }
                let (k, v) = self.parse_map_entry_from(trimmed, indent, line_no)?;
                if !seen.insert(k.clone()) {
                    return Err(format!("duplicate key `{k}` (line {line_no})"));
                }
                entries.push((k, v));
            }
            Ok(Node {
                line: start_line,
                kind: YamlValue::Map(entries),
            })
        }

        fn parse_map_entry_from(
            &mut self,
            text: &'a str,
            indent: usize,
            line_no: usize,
        ) -> Result<(String, Node), String> {
            if text == "?" || text.starts_with("? ") {
                return Err(format!(
                    "explicit `?` keys are not supported (line {line_no})"
                ));
            }
            let (key, after_colon) = parse_map_key(text, line_no)?;
            let ws = after_colon.bytes().take_while(|&b| b == b' ').count();
            let rest = &after_colon[ws..];

            if rest.is_empty() || (ws > 0 && rest.starts_with('#')) {
                self.pos += 1;
                if let Some(next_idx) = self.peek_non_blank() {
                    let next_indent = self.lines[next_idx].indent;
                    if next_indent > indent {
                        let child = self.parse_block(next_indent)?;
                        return Ok((key, child));
                    }
                    if next_indent == indent && is_seq_start(self.lines[next_idx].trimmed) {
                        let child = self.parse_seq(next_indent)?;
                        return Ok((key, child));
                    }
                }
                return Ok((
                    key,
                    Node {
                        line: line_no,
                        kind: YamlValue::Null,
                    },
                ));
            }

            if ws == 0 {
                return Err(format!("missing space after `:` (line {line_no})"));
            }

            if rest.starts_with('|') || rest.starts_with('>') {
                let s = self.parse_block_scalar(rest, indent, line_no)?;
                return Ok((
                    key,
                    Node {
                        line: line_no,
                        kind: YamlValue::Scalar(s),
                    },
                ));
            }

            let val = parse_inline_value(rest, line_no)?;
            self.pos += 1;
            if let Some(next_idx) = self.peek_non_blank()
                && self.lines[next_idx].indent > indent
            {
                return Err(format!(
                    "unexpected indentation or multi-line scalar (line {})",
                    self.lines[next_idx].no
                ));
            }
            Ok((
                key,
                Node {
                    line: line_no,
                    kind: val,
                },
            ))
        }

        fn parse_block_scalar(
            &mut self,
            header_raw: &str,
            parent_indent: usize,
            header_line: usize,
        ) -> Result<String, String> {
            let header = strip_trailing_comment(header_raw);
            let (folded, strip_final) = match header {
                "|" => (false, false),
                "|-" => (false, true),
                ">" => (true, false),
                ">-" => (true, true),
                _ => {
                    return Err(format!(
                        "unsupported block scalar header `{header}` (line {header_line})"
                    ));
                }
            };

            self.pos += 1;
            let mut block_indent: Option<usize> = None;
            let mut raw_lines: Vec<&'a str> = Vec::new();
            let mut pending_blanks: usize = 0;

            while self.pos < self.lines.len() {
                let l = &self.lines[self.pos];
                if l.trimmed.is_empty() {
                    pending_blanks += 1;
                    self.pos += 1;
                    continue;
                }
                if l.indent <= parent_indent {
                    break;
                }
                let bi = match block_indent {
                    Some(b) => {
                        if l.indent < b {
                            return Err(format!(
                                "invalid indentation in block scalar (line {})",
                                l.no
                            ));
                        }
                        b
                    }
                    None => {
                        block_indent = Some(l.indent);
                        l.indent
                    }
                };
                raw_lines.extend(std::iter::repeat_n("", pending_blanks));
                pending_blanks = 0;
                raw_lines.push(&l.raw[bi..]);
                self.pos += 1;
            }

            if raw_lines.is_empty() {
                return Ok(String::new());
            }

            let mut out = String::new();
            if folded {
                let mut prev_non_empty = false;
                for (i, line) in raw_lines.iter().enumerate() {
                    if line.is_empty() {
                        out.push('\n');
                        prev_non_empty = false;
                    } else {
                        if i > 0 && prev_non_empty {
                            out.push(' ');
                        }
                        out.push_str(line);
                        prev_non_empty = true;
                    }
                }
            } else {
                out.push_str(&raw_lines.join("\n"));
            }

            if !strip_final {
                out.push('\n');
            }
            Ok(out)
        }
    }

    fn is_seq_start(trimmed: &str) -> bool {
        trimmed == "-" || trimmed.starts_with("- ")
    }

    fn strip_trailing_comment(s: &str) -> &str {
        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'#' && i > 0 && bytes[i - 1] == b' ' {
                return s[..i].trim_end_matches(' ');
            }
            i += 1;
        }
        s.trim_end_matches(' ')
    }

    fn looks_like_mapping_entry(s: &str) -> bool {
        if s.starts_with('\'') {
            if let Ok((_, rest)) = parse_single_quoted_prefix(s, 0) {
                let rest = rest.trim_start_matches(' ');
                return rest == ":" || rest.starts_with(": ");
            }
            return false;
        }
        if s.starts_with('"') {
            if let Ok((_, rest)) = parse_double_quoted_prefix(s, 0) {
                let rest = rest.trim_start_matches(' ');
                return rest == ":" || rest.starts_with(": ");
            }
            return false;
        }
        find_plain_colon(s).is_some()
    }

    fn find_plain_colon(s: &str) -> Option<usize> {
        let bytes = s.as_bytes();
        for i in 0..bytes.len() {
            if bytes[i] == b'#' && i > 0 && bytes[i - 1] == b' ' {
                return None;
            }
            if bytes[i] == b':' && (i + 1 == bytes.len() || bytes[i + 1] == b' ') {
                return Some(i);
            }
        }
        None
    }

    fn parse_map_key(s: &str, line_no: usize) -> Result<(String, &str), String> {
        if s.starts_with('\'') {
            let (key, rest) = parse_single_quoted_prefix(s, line_no)?;
            let rest = rest.trim_start_matches(' ');
            let Some(after) = rest.strip_prefix(':') else {
                return Err(format!("expected `:` after quoted key (line {line_no})"));
            };
            return Ok((key, after));
        }
        if s.starts_with('"') {
            let (key, rest) = parse_double_quoted_prefix(s, line_no)?;
            let rest = rest.trim_start_matches(' ');
            let Some(after) = rest.strip_prefix(':') else {
                return Err(format!("expected `:` after quoted key (line {line_no})"));
            };
            return Ok((key, after));
        }
        let Some(colon) = find_plain_colon(s) else {
            return Err(format!("expected mapping key `:` (line {line_no})"));
        };
        let key = s[..colon].trim_end_matches(' ');
        if key.is_empty() {
            return Err(format!("empty mapping key (line {line_no})"));
        }
        if key == "<<" {
            return Err(format!("merge key `<<` is not supported (line {line_no})"));
        }
        check_plain_start(key, line_no)?;
        Ok((key.to_owned(), &s[colon + 1..]))
    }

    fn check_plain_start(s: &str, line_no: usize) -> Result<(), String> {
        let Some(first) = s.chars().next() else {
            return Ok(());
        };
        if matches!(
            first,
            '!' | '&' | '*' | '{' | '[' | '|' | '>' | '@' | '`' | '%'
        ) || s == "?"
            || s.starts_with("? ")
        {
            return Err(format!(
                "unsupported YAML syntax starting with `{first}` (line {line_no})"
            ));
        }
        Ok(())
    }

    fn parse_inline_value(s: &str, line_no: usize) -> Result<YamlValue, String> {
        if s.starts_with('\'') {
            let (val, rest) = parse_single_quoted_prefix(s, line_no)?;
            check_trailing_after_quoted(rest, line_no)?;
            return Ok(YamlValue::Scalar(val));
        }
        if s.starts_with('"') {
            let (val, rest) = parse_double_quoted_prefix(s, line_no)?;
            check_trailing_after_quoted(rest, line_no)?;
            return Ok(YamlValue::Scalar(val));
        }
        let cleaned = strip_trailing_comment(s);
        if cleaned == "[]" {
            return Ok(YamlValue::Seq(Vec::new()));
        }
        if cleaned == "{}" {
            return Ok(YamlValue::Map(Vec::new()));
        }
        check_plain_start(cleaned, line_no)?;
        Ok(YamlValue::Scalar(cleaned.to_owned()))
    }

    fn check_trailing_after_quoted(rest: &str, line_no: usize) -> Result<(), String> {
        let ws = rest.bytes().take_while(|&b| b == b' ').count();
        let after = &rest[ws..];
        if after.is_empty() || (ws > 0 && after.starts_with('#')) {
            Ok(())
        } else {
            Err(format!(
                "unexpected trailing content after quoted scalar (line {line_no})"
            ))
        }
    }

    fn parse_single_quoted_prefix(s: &str, line_no: usize) -> Result<(String, &str), String> {
        let bytes = s.as_bytes();
        let mut i = 1;
        let mut out = String::new();
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    out.push('\'');
                    i += 2;
                    continue;
                }
                return Ok((out, &s[i + 1..]));
            }
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        Err(format!(
            "unterminated single-quoted scalar (line {line_no})"
        ))
    }

    fn parse_double_quoted_prefix(s: &str, line_no: usize) -> Result<(String, &str), String> {
        let mut chars = s[1..].char_indices();
        let mut out = String::new();
        while let Some((idx, ch)) = chars.next() {
            match ch {
                '"' => {
                    return Ok((out, &s[1 + idx + 1..]));
                }
                '\\' => {
                    let Some((_, esc)) = chars.next() else {
                        return Err(format!(
                            "unterminated escape in double-quoted scalar (line {line_no})"
                        ));
                    };
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'u' => {
                            let mut hex = String::with_capacity(4);
                            for _ in 0..4 {
                                let Some((_, h)) = chars.next() else {
                                    return Err(format!(
                                        "incomplete \\uXXXX escape (line {line_no})"
                                    ));
                                };
                                hex.push(h);
                            }
                            let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                                format!("invalid \\uXXXX escape `\\u{hex}` (line {line_no})")
                            })?;
                            let decoded = char::from_u32(code).ok_or_else(|| {
                                format!("invalid Unicode scalar `\\u{hex}` (line {line_no})")
                            })?;
                            out.push(decoded);
                        }
                        other => {
                            return Err(format!(
                                "unsupported escape `\\{other}` in double-quoted scalar (line {line_no})"
                            ));
                        }
                    }
                }
                _ => out.push(ch),
            }
        }
        Err(format!(
            "unterminated double-quoted scalar (line {line_no})"
        ))
    }
}
