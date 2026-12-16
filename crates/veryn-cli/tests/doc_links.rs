use std::{
    collections::BTreeSet,
    env, fs,
    path::{Component, Path, PathBuf},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

fn markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                if name != "target" && !name.to_string_lossy().starts_with('.') {
                    dirs.push(path);
                }
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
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
    if line.trim().is_empty() {
        return true;
    }
    let Some(rest) = strip_up_to_3_spaces(line) else {
        return false;
    };
    rest.starts_with("<!--")
        || parse_fence_open(line).is_some()
        || heading_level(line).is_some()
        || is_list_item(line)
}

fn scan_paragraph(paragraph: &str, start_line: usize, keep_code: bool) -> Vec<(usize, String)> {
    let mut visible = String::new();
    let mut pos = 0;
    while pos < paragraph.len() {
        if paragraph.as_bytes()[pos] == b'`' {
            let run_len = paragraph[pos..].bytes().take_while(|&b| b == b'`').count();
            let after_open = pos + run_len;
            if let Some(rel) = find_matching_backtick_run(&paragraph[after_open..], run_len) {
                let close_end = after_open + rel + run_len;
                let span = &paragraph[pos..close_end];
                if keep_code {
                    visible.push_str(span);
                } else {
                    visible.push('\0');
                    let newlines = span.matches('\n').count();
                    for _ in 0..newlines {
                        visible.push('\n');
                    }
                    if newlines > 0 {
                        visible.push('\0');
                    }
                }
                pos = close_end;
            } else {
                visible.push_str(&paragraph[pos..after_open]);
                pos = after_open;
            }
            continue;
        }
        if paragraph[pos..].starts_with("<!--") {
            let after_open = pos + 4;
            if let Some(rel_end) = paragraph[after_open..].find("-->") {
                let after_close = after_open + rel_end + 3;
                let comment = &paragraph[pos..after_close];
                let newlines = comment.matches('\n').count();
                for _ in 0..newlines {
                    visible.push('\n');
                }
                let line_tail = paragraph[after_close..]
                    .split('\n')
                    .next()
                    .unwrap_or_default();
                if !line_tail.trim().is_empty() {
                    visible.push('\0');
                }
                pos = after_close;
                continue;
            }
            visible.push_str("<!--");
            pos = after_open;
            continue;
        }
        let ch = paragraph[pos..].chars().next().unwrap();
        visible.push(ch);
        pos += ch.len_utf8();
    }
    visible
        .split('\n')
        .enumerate()
        .map(|(offset, line)| (start_line + offset, line.to_owned()))
        .collect()
}

fn prose(text: &str, keep_code: bool) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    while let Some((idx, line)) = lines.next() {
        let Some(start) = strip_up_to_3_spaces(line) else {
            continue;
        };
        if start.trim().is_empty() {
            continue;
        }
        if let Some(after) = start.strip_prefix("<!--") {
            if !after.contains("-->") {
                lines.by_ref().find(|(_, l)| l.contains("-->"));
            }
            continue;
        }
        if let Some((marker, open_len)) = parse_fence_open(line) {
            for (_, body) in lines.by_ref() {
                if is_fence_close(body, marker, open_len) {
                    break;
                }
            }
            continue;
        }
        let mut paragraph = line.to_owned();
        if heading_level(line).is_none() {
            while let Some((_, next)) = lines.next_if(|(_, s)| !ends_paragraph(s)) {
                paragraph.push('\n');
                paragraph.push_str(next);
            }
        }
        out.extend(scan_paragraph(&paragraph, idx + 1, keep_code));
    }
    out
}

fn links(text: &str) -> Vec<(usize, String)> {
    let mut result = Vec::new();
    for (number, plain) in prose(text, false) {
        if let Some(rest) = strip_up_to_3_spaces(&plain)
            && let Some((label, value)) = rest.strip_prefix('[').and_then(|s| s.split_once("]:"))
            && !label.is_empty()
            && !label.contains(']')
            && let Some(target) = value.split_whitespace().next()
            && !target.contains('\0')
        {
            result.push((number, target.to_owned()));
        }
        // A linked image has two destinations, one after each closing bracket.
        for value in plain.split("](").skip(1) {
            let Some((inside, _)) = value.split_once(')') else {
                continue;
            };
            if let Some(target) = inside.split_whitespace().next()
                && !target.contains('\0')
            {
                result.push((number, target.to_owned()));
            }
        }
    }
    result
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

fn anchors(text: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for (_, line) in prose(text, true) {
        let Some(rest_after_indent) = strip_up_to_3_spaces(&line) else {
            continue;
        };
        let text = rest_after_indent.trim_start_matches('#');
        if !(1..=6).contains(&(rest_after_indent.len() - text.len()))
            || !(text.is_empty() || text.starts_with([' ', '\t']))
        {
            continue;
        }
        let base = slug(rest_after_indent);
        if !ids.insert(base.clone()) {
            let mut n = 1;
            while !ids.insert(format!("{base}-{n}")) {
                n += 1;
            }
        }
    }
    ids
}

fn resolve(source: &Path, path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return Some(source.to_owned());
    }
    // Keep the stack relative to the repository, so an empty pop crosses its boundary.
    let mut dest = source.parent().unwrap().to_owned();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(name) => dest.push(name),
            Component::CurDir => {}
            Component::ParentDir if dest.pop() => {}
            _ => return None,
        }
    }
    Some(dest)
}

fn check(root: &Path) -> (usize, usize, Vec<String>) {
    let files = markdown_files(root);
    let mut checked = 0;
    let mut errors = Vec::new();
    for file in &files {
        let source = file.strip_prefix(root).unwrap();
        for (line, target) in links(&fs::read_to_string(file).unwrap()) {
            if ["http://", "https://", "mailto:"]
                .iter()
                .any(|p| target.starts_with(p))
            {
                continue;
            }
            checked += 1;
            let (path, anchor) = target.split_once('#').unwrap_or((&target, ""));
            let dest = resolve(source, path).map(|p| root.join(p));
            let reason = match dest {
                None => "outside repository",
                Some(p) if !p.exists() => "missing file",
                Some(p)
                    if !anchor.is_empty()
                        && p.extension().is_some_and(|ext| ext == "md")
                        && p.is_file()
                        && !anchors(&fs::read_to_string(&p).unwrap()).contains(anchor) =>
                {
                    "missing anchor"
                }
                _ => continue,
            };
            errors.push(format!("{}:{line}: {target}: {reason}", source.display()));
        }
    }
    (files.len(), checked, errors)
}

#[test]
fn doc_links_resolve() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let (files, checked, errors) = check(root);
    eprintln!("{files} Markdown files, {checked} relative links");
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(files >= 80);
    assert!(checked >= 36);
}

#[test]
fn doc_links_slugs_match_github() {
    assert_eq!(slug("## Unknown causes"), "unknown-causes");
    assert_eq!(slug("## 1. Install"), "1-install");
    assert_eq!(
        slug(" ### `veryn diff` exit status "),
        "veryn-diff-exit-status"
    );
    assert_eq!(slug("## A/B: test_case"), "ab-test_case");
    assert_eq!(
        anchors("## Notes\n## Notes\n```md\n## Fenced\n```\n### Notes"),
        BTreeSet::from(["notes", "notes-1", "notes-2"].map(String::from))
    );
    assert_eq!(
        anchors("#notaheading\n####### seven\n## Real"),
        BTreeSet::from(["real".to_owned()])
    );
}

#[test]
fn doc_links_extractor_skips_code_and_urls() {
    let text = "[x](a.md#b) ![i](img.png \"title\")\n  ```md\n[y](c.md)\n```\n\
                `[z](d.md)`\n[r]: docs/r.md\n[url](https://example.com/x)\n\
                [![b](badge.svg)](LICENSE)";
    assert_eq!(
        links(text),
        [
            (1, "a.md#b".into()),
            (1, "img.png".into()),
            (6, "docs/r.md".into()),
            (7, "https://example.com/x".into()),
            (8, "badge.svg".into()),
            (8, "LICENSE".into()),
        ]
    );
}

#[test]
fn doc_links_rejects_broken_targets() {
    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!("veryn-doc-links-{}-{nonce}", process::id()));
    fs::create_dir(&root).unwrap();
    let tree = Tree(root);
    let root = &tree.0;
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/b.md"), "## Real part\n").unwrap();
    fs::write(
        root.join("a.md"),
        "[ok](sub/b.md)\n[part](sub/b.md#real-part)\n\
        [bad](sub/b.md#missing)\n[absent](nope.md)\n[out](../outside.md)\n\
        [here](#local)\n[web](https://example.com)",
    )
    .unwrap();
    let (files, checked, errors) = check(root);
    assert_eq!((files, checked), (2, 6));
    assert_eq!(
        errors,
        [
            "a.md:3: sub/b.md#missing: missing anchor",
            "a.md:4: nope.md: missing file",
            "a.md:5: ../outside.md: outside repository",
            "a.md:6: #local: missing anchor",
        ]
    );
    for name in ["sub/target", ".hidden"] {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("ignored.md"), "[bad](missing)").unwrap();
    }
    fs::write(root.join("sub/data.txt"), "data").unwrap();
    fs::write(
        root.join("sub/b.md"),
        "## Real part\n[a](../a.md) [self](./b.md#real-part)\n\
        [data](data.txt#ignored) [directory](..) [mail](mailto:x@example.com)",
    )
    .unwrap();
    assert_eq!(check(root), (2, 10, errors));
}

#[test]
fn doc_links_visible_headings() {
    let doc = "\
<!-- ## Hidden inline -->
<!--
## Hidden multi
-->
#<!-- --># Split heading
    ## Indented four
\t## Indented tab
```md
## In backticks
```
~~~md
## In tildes
~~~
````md
```
## Inner short backtick
````
~~~
~~~rust
## Tilde suffix close
~~~
```md
    ```
## Indented close
```
<!-- ## Shared -->
~~~
## Shared
~~~
    ## Shared
## Shared
   ## Three spaces
## Trailing note <!-- harmless -->
## `veryn check` flags
```md
   ```
## After three close
Text <!--
## After inline open
-->
";
    let ids = anchors(doc);
    for hidden in [
        "hidden-inline",
        "hidden-multi",
        "split-heading",
        "indented-four",
        "indented-tab",
        "in-backticks",
        "in-tildes",
        "inner-short-backtick",
        "tilde-suffix-close",
        "indented-close",
        "shared-1",
    ] {
        assert!(
            !ids.contains(hidden),
            "hidden heading anchor '{hidden}' must not be visible"
        );
    }
    for visible in [
        "shared",
        "three-spaces",
        "trailing-note",
        "veryn-check-flags",
        "after-three-close",
        "after-inline-open",
    ] {
        assert!(
            ids.contains(visible),
            "visible heading anchor '{visible}' must be present"
        );
    }

    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!(
        "veryn-doc-links-headings-{}-{nonce}",
        process::id()
    ));
    fs::create_dir(&root).unwrap();
    let tree = Tree(root);
    let root = &tree.0;
    fs::write(root.join("target.md"), "<!--\n## Hidden\n-->\n").unwrap();
    fs::write(root.join("index.md"), "[jump](target.md#hidden)\n").unwrap();
    assert_eq!(
        check(root),
        (
            2,
            1,
            vec!["index.md:1: target.md#hidden: missing anchor".to_owned()]
        )
    );
    fs::write(root.join("target.md"), "## Hidden\n").unwrap();
    assert_eq!(check(root), (2, 1, Vec::new()));
}

#[test]
fn doc_links_visible_destinations() {
    let text = "\
[a](a.md) <!-- note --> [b](b.md)
<!-- start --> [hidden-start](hs.md)
[end](e.md) <!-- end -->
<!--
[hidden-multi](hm.md)
--> [hidden-after-close](hac.md)
See `<!--` [after-single](ok1.md)
See ``<!--`` [after-double](ok2.md)
[split]<!-- -->(no1.md) [split]`code`(no2.md)
[`veryn diff`](diff.md) ``[code1](c1.md)`` `` ` [code2](c2.md) ``
Intro <!--
- [after-inline-list](ok3.md)
-->
Intro <!-- line one
[hidden-two-line](h2.md) --> [after-two-line](ok4.md)
Text <!--
~~~md
[in-tilde](t.md)
~~~
-->
[after-tilde](ok5.md)
";
    assert_eq!(
        links(text),
        [
            (1, "a.md".into()),
            (1, "b.md".into()),
            (3, "e.md".into()),
            (7, "ok1.md".into()),
            (8, "ok2.md".into()),
            (10, "diff.md".into()),
            (12, "ok3.md".into()),
            (15, "ok4.md".into()),
            (21, "ok5.md".into()),
        ]
    );

    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!("veryn-doc-links-dests-{}-{nonce}", process::id()));
    fs::create_dir(&root).unwrap();
    let tree = Tree(root);
    let root = &tree.0;
    fs::write(
        root.join("a.md"),
        "~~~\n[ignored](missing1.md)\n~~~\n<!--\n[ignored](missing2.md)\n-->\n\n[real](gone.md)\n",
    )
    .unwrap();
    assert_eq!(
        check(root),
        (1, 1, vec!["a.md:8: gone.md: missing file".to_owned()])
    );
    fs::write(root.join("gone.md"), "# Gone\n").unwrap();
    assert_eq!(check(root), (2, 1, Vec::new()));

    // Point 1: 4-space indented `<!--` after a blank line is indented code, not a comment block;
    // 3-space `   <!--` is a comment block; indented `<!--` inside a paragraph is an inline opener.
    let indented_opener = "\
Intro.

    <!--

## Visible
[x](missing.md)

--> end
";
    assert!(anchors(indented_opener).contains("visible"));
    assert_eq!(links(indented_opener), [(6, "missing.md".into())]);
    fs::write(root.join("indented.md"), indented_opener).unwrap();
    assert_eq!(
        check(root),
        (
            3,
            2,
            vec!["indented.md:6: missing.md: missing file".to_owned()]
        )
    );
    fs::write(root.join("missing.md"), "# Ok\n").unwrap();
    assert_eq!(check(root), (4, 2, Vec::new()));

    let three_space_opener = "\
Intro.

   <!--

## Hidden
[x](nope.md)

--> end
";
    assert!(!anchors(three_space_opener).contains("hidden"));
    assert!(links(three_space_opener).is_empty());

    let inline_indented_opener = "\
Intro.
    <!-- [hidden](nope.md)
still hidden --> [ok](missing.md)
";
    assert_eq!(links(inline_indented_opener), [(3, "missing.md".into())]);

    // Point 2: wrapped inline code span across paragraph lines does not hide a following link,
    // while a link inside the wrapped code span stays skipped.
    let wrapped_code = "Text `a\nb` [x](missing2.md) `c` end\n";
    assert_eq!(links(wrapped_code), [(2, "missing2.md".into())]);
    let wrapped_code_hidden = "Text `a\n[ignored](nope.md)` end\n";
    assert!(links(wrapped_code_hidden).is_empty());
    fs::write(root.join("wrapped.md"), wrapped_code).unwrap();
    assert_eq!(
        check(root),
        (
            5,
            3,
            vec!["wrapped.md:2: missing2.md: missing file".to_owned()]
        )
    );
    fs::write(root.join("missing2.md"), "# Ok\n").unwrap();
    assert_eq!(check(root), (6, 3, Vec::new()));

    // Fence containing `-->` after `Text <!--` closes the paragraph before the fence and leaves
    // the link after the fence visible.
    let fence_with_close = "Text <!--\n```md\n-->\n```\n[x](missing3.md)\n";
    assert_eq!(links(fence_with_close), [(5, "missing3.md".into())]);
    fs::write(root.join("fence.md"), fence_with_close).unwrap();
    assert_eq!(
        check(root),
        (
            7,
            4,
            vec!["fence.md:5: missing3.md: missing file".to_owned()]
        )
    );
    fs::write(root.join("missing3.md"), "# Ok\n").unwrap();
    assert_eq!(check(root), (8, 4, Vec::new()));
}
