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

fn prose(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fenced = false;
    text.lines().enumerate().filter_map(move |(i, line)| {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            return None;
        }
        (!fenced).then_some((i + 1, line))
    })
}

fn links(text: &str) -> Vec<(usize, String)> {
    let mut result = Vec::new();
    for (number, line) in prose(text) {
        let mut plain = String::new();
        let mut rest = line;
        while let Some((before, after)) = rest.split_once('`') {
            let Some((_, tail)) = after.split_once('`') else {
                break;
            };
            plain.push_str(before);
            rest = tail;
        }
        plain.push_str(rest);
        if let Some((label, value)) = plain
            .trim_start()
            .strip_prefix('[')
            .and_then(|s| s.split_once("]:"))
            && !label.is_empty()
            && !label.contains(']')
            && let Some(target) = value.split_whitespace().next()
        {
            result.push((number, target.to_owned()));
        }
        // A linked image has two destinations, one after each closing bracket.
        for value in plain.split("](").skip(1) {
            let target = value.split(')').next().unwrap();
            if let Some(target) = target.split_whitespace().next() {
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
    for (_, line) in prose(text) {
        let line = line.trim_start();
        let text = line.trim_start_matches('#');
        if !(1..=6).contains(&(line.len() - text.len()))
            || !(text.is_empty() || text.starts_with([' ', '\t']))
        {
            continue;
        }
        let base = slug(line);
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
