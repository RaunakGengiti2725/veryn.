use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const DENIED: &[&str] = &[
    "reqwest",
    "hyper",
    "ureq",
    "h2",
    "curl",
    "curl-sys",
    "isahc",
    "surf",
    "attohttpc",
    "rustls",
    "native-tls",
    "openssl",
    "openssl-sys",
    "async-openai",
    "ollama-rs",
    "candle-core",
    "ort",
    "tch",
    "llama-cpp-2",
];

fn packages(lock: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut graph = BTreeMap::<_, Vec<_>>::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut lines = block.lines().map(str::trim);
        let name = lines
            .find_map(|line| line.strip_prefix("name = "))
            .unwrap()
            .trim_matches('"');
        // Merge versions so no dependency edge disappears on a name collision.
        let deps = graph.entry(name).or_default();
        if lines.any(|line| line == "dependencies = [") {
            for line in lines.take_while(|line| *line != "]") {
                let entry = line.trim_end_matches(',').trim_matches('"');
                deps.push(entry.split_whitespace().next().unwrap());
            }
        }
    }
    graph
}

fn closure(lock: &str) -> BTreeMap<&str, String> {
    let graph = packages(lock);
    let mut paths = BTreeMap::new();
    let mut pending = vec![("veryn-cli", String::from("veryn-cli"))];
    while let Some((name, path)) = pending.pop() {
        if paths.contains_key(name) {
            continue;
        }
        if let Some(deps) = graph.get(name) {
            for &dep in deps {
                pending.push((dep, format!("{path} -> {dep}")));
            }
        }
        paths.insert(name, path);
    }
    paths
}

#[test]
fn p2_check_closure_has_no_model_client() {
    let lock =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
    let paths = closure(&lock);
    assert!(paths.len() >= 148, "only {} packages reached", paths.len());
    for (name, path) in paths {
        assert!(
            !(DENIED.contains(&name)
                || name.starts_with("openai")
                || name.starts_with("anthropic")),
            "denied package {name}: {path}"
        );
    }
}

#[test]
fn p2_closure_is_transitive() {
    let paths = closure(
        r#"
[[package]]
name = "veryn-cli"
dependencies = [
 "a 1.0.0",
]
[[package]]
name = "a"
dependencies = [
 "b",
]
[[package]]
name = "b"
dependencies = [
 "reqwest 0.12.0 (registry+x)",
]
[[package]]
name = "b"
version = "2.0.0"
[[package]]
name = "unused"
"#,
    );
    assert_eq!(paths["reqwest"], "veryn-cli -> a -> b -> reqwest");
    assert!(!paths.contains_key("unused"));
}

fn socket(line: &str) -> bool {
    ["std::net::", "TcpStream", "TcpListener", "UdpSocket"]
        .iter()
        .any(|token| line.contains(token))
}

fn scan(dir: &Path, hits: &mut Vec<String>) -> usize {
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += scan(&path, hits);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            count += 1;
            for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                if socket(line) {
                    hits.push(format!("{}:{}", path.display(), index + 1));
                }
            }
        }
    }
    count
}

#[test]
fn p2_core_opens_no_sockets() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut hits = Vec::new();
    let mut count = 0;
    for name in ["veryn-core", "veryn-lang", "veryn-verify"] {
        count += scan(&crates.join(name).join("src"), &mut hits);
    }
    assert!(count >= 134, "only {count} Rust files scanned");
    assert!(hits.is_empty(), "socket references:\n{}", hits.join("\n"));
}

#[test]
fn p2_socket_scan_flags_tcp() {
    assert!(socket("use std::net::TcpStream;"));
    assert!(socket("let s = UdpSocket::bind(x);"));
    assert!(socket("// TcpListener"));
    assert!(socket("TcpStream"));
    assert!(socket("std::net::IpAddr"));
    assert!(!socket("use std::os::unix::net::UnixStream;"));
}

const README: &str = include_str!("../../../benchmarks/README.md");

fn p2_row(readme: &str) -> Option<Vec<&str>> {
    let mut table = readme
        .lines()
        .skip_while(|s| !s.starts_with('|'))
        .take_while(|s| s.starts_with('|'));
    if table.next()? != "| id | metric | definition | unit | status |"
        || table.next()? != "| --- | --- | --- | --- | --- |"
    {
        return None;
    }
    let row = table.find(|line| line.starts_with("| P2 |"))?;
    let cells: Vec<_> = row
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .map(str::trim)
        .collect();
    (cells.len() == 5).then_some(cells)
}

#[test]
fn p2_table_rejects_extra_columns() {
    let text = README.replace("\r\n", "\n");
    let header = text.lines().find(|s| s.starts_with('|')).unwrap();
    let separator = text
        .lines()
        .skip_while(|s| !s.starts_with('|'))
        .nth(1)
        .unwrap();
    let row = text.lines().find(|s| s.starts_with("| P2 |")).unwrap();
    for newline in ["\n", "\r\n"] {
        let doc = text.replace('\n', newline);
        assert!(p2_row(&doc).is_some());
        for line in [header, separator, row] {
            assert!(
                p2_row(&doc.replacen(line, &format!("{line}|"), 1)).is_none(),
                "{line}"
            );
        }
    }
}

#[test]
fn p2_readme_row_points_here() {
    let cells = p2_row(README).unwrap();
    assert!(cells[2].contains("This is not a measurement."));
    assert!(
        cells
            .last()
            .unwrap()
            .contains("crates/veryn-cli/tests/bench_p2_property.rs")
    );
}
