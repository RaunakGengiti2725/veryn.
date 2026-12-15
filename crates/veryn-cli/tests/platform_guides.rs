use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const INSTALL: &str = "## Prebuilt binaries";
const NPM: &str = "## How the launcher selects a binary";
const RELEASE: &str = include_str!("../../../.github/workflows/release.yml");
const SYSTEMS: [(&str, &str, &str, &str); 4] = [
    ("Linux with glibc", "Intel or AMD 64-bit", "linux", "x64"),
    ("Linux with glibc", "ARM64", "linux", "arm64"),
    ("macOS", "Apple silicon", "darwin", "arm64"),
    ("macOS", "Intel", "darwin", "x64"),
];

type Check<T> = Result<T, &'static str>;
type Table<'a> = BTreeMap<&'a str, BTreeMap<&'a str, &'a str>>;

fn table<'a>(text: &'a str, heading: &str, labels: &[&str]) -> Check<Table<'a>> {
    let mut lines = text
        .lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| !line.starts_with('#'))
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let body = line
                .strip_prefix('|')
                .and_then(|s| s.strip_suffix('|'))
                .ok_or("table borders")?;
            let cells: Vec<_> = body.split('|').map(str::trim).collect();
            if cells.len() != labels.len() {
                return Err("column count");
            }
            Ok(cells)
        });
    let header = lines.next().ok_or("missing table")??;
    if header[0] != labels[0] || !labels.iter().all(|label| header.contains(label)) {
        return Err("column labels");
    }
    if lines
        .next()
        .ok_or("missing separator")??
        .iter()
        .any(|cell| *cell != "---")
    {
        return Err("table separator");
    }
    let mut rows = Table::new();
    for row in lines {
        let cells = row?;
        let values = header[1..]
            .iter()
            .copied()
            .zip(cells[1..].iter().copied())
            .collect();
        if rows.insert(cells[0], values).is_some() {
            return Err("duplicate row");
        }
    }
    Ok(rows)
}

#[derive(Clone)]
struct Guides {
    install: String,
    npm: String,
    manifests: BTreeMap<&'static str, Value>,
}

impl Guides {
    fn read() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manifests = [
            "veryn-darwin-arm64",
            "veryn-darwin-x64",
            "veryn-linux-arm64-gnu",
            "veryn-linux-x64-gnu",
        ]
        .map(|name| {
            let path = root.join("npm/platforms").join(name).join("package.json");
            (
                name,
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap(),
            )
        });
        Self {
            install: fs::read_to_string(root.join("docs/install.md")).unwrap(),
            npm: fs::read_to_string(root.join("docs/npm.md")).unwrap(),
            manifests: manifests.into(),
        }
    }

    fn check(&self) -> Check<()> {
        let install = table(&self.install, INSTALL, &["System", "Target"])?;
        let npm = table(&self.npm, NPM, &["Platform", "arm64", "x64"])?;
        if install.len() != 4 || npm.len() != 2 {
            return Err("row count");
        }
        let mut matrix: Vec<_> = RELEASE
            .lines()
            .skip_while(|line| *line != "      matrix:")
            .skip(1)
            .take_while(|line| line.starts_with("        "))
            .filter_map(|line| line.strip_prefix("          - target: "))
            .collect();
        let mut targets = Vec::new();
        for (platform, processor, os, cpu) in SYSTEMS {
            let system = format!("{platform}, {processor}");
            let arch = if cpu == "x64" { "x86_64" } else { "aarch64" };
            let (abi, suffix) = if os == "linux" {
                ("unknown-linux-gnu", "-gnu")
            } else {
                ("apple-darwin", "")
            };
            let target = format!("{arch}-{abi}");
            if install.get(system.as_str()).ok_or("system label")?["Target"]
                != format!("`{target}`")
            {
                return Err("system target");
            }
            targets.push(target);
            let name = format!("veryn-{os}-{cpu}{suffix}");
            if npm.get(platform).ok_or("platform label")?[cpu] != format!("`{name}`") {
                return Err("platform package");
            }
            let manifest = &self.manifests[name.as_str()];
            if manifest["name"] != name
                || manifest["os"] != json!([os])
                || manifest["cpu"] != json!([cpu])
            {
                return Err("manifest identity");
            }
        }
        targets.sort();
        matrix.sort_unstable();
        if targets != matrix {
            return Err("release matrix");
        }
        Ok(())
    }
}

#[test]
fn platform_guides_match_targets() {
    Guides::read().check().unwrap();
}

fn exchange(text: &str, a: &str, b: &str) -> String {
    assert!(text.contains(a) && text.contains(b));
    text.replacen(a, "@swap@", 1)
        .replacen(b, a, 1)
        .replacen("@swap@", b, 1)
}

#[test]
fn platform_guides_accept_reordering() {
    let mut guides = Guides::read();
    let row = |prefix: &str| {
        guides
            .install
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap()
    };
    guides.install = exchange(
        &guides.install,
        row("| macOS, Intel"),
        row("| Linux with glibc, ARM64"),
    );
    guides.install = guides
        .install
        .replace(INSTALL, &format!("{INSTALL}\n\nUnrelated prose."));
    guides.check().unwrap();
    let before = table(&guides.npm, NPM, &["Platform", "arm64", "x64"]).unwrap();
    let mut reordered = String::from("| Platform | x64 | arm64 |\n| --- | --- | --- |\n");
    for (label, cells) in before {
        reordered.push_str(&format!(
            "| {label} | {} | {} |\n",
            cells["x64"], cells["arm64"]
        ));
    }
    guides.npm = format!("{NPM}\n\n{reordered}");
    guides.check().unwrap();
}

#[test]
fn platform_guides_reject_swaps() {
    let mut guides = Guides::read();
    // Keep mutations inside the table even if prose repeats a package or target.
    for (text, heading) in [(&mut guides.install, INSTALL), (&mut guides.npm, NPM)] {
        let rows = text
            .lines()
            .skip_while(|line| *line != heading)
            .skip_while(|line| !line.starts_with('|'))
            .take_while(|line| line.starts_with('|'))
            .collect::<Vec<_>>();
        *text = format!("{heading}\n{}\n", rows.join("\n"));
    }
    guides.check().unwrap();
    let install = |text| {
        Guides {
            install: text,
            ..guides.clone()
        }
        .check()
    };
    let npm = |text| {
        Guides {
            npm: text,
            ..guides.clone()
        }
        .check()
    };
    let linux = "`x86_64-unknown-linux-gnu`";
    let mac = "`x86_64-apple-darwin`";
    let swapped = exchange(&guides.install, linux, mac);
    // A destination-only comparison misses this exchange across systems.
    let destinations = |text: &str| {
        let mut values: Vec<_> = table(text, INSTALL, &["System", "Target"])
            .unwrap()
            .values()
            .map(|row| row["Target"].to_owned())
            .collect();
        values.sort();
        values
    };
    assert_eq!(destinations(&swapped), destinations(&guides.install));
    assert_eq!(install(swapped), Err("system target"));
    let swapped = exchange(&guides.npm, "`veryn-darwin-arm64`", "`veryn-darwin-x64`");
    let mac_packages = |text: &str| {
        let rows = table(text, NPM, &["Platform", "arm64", "x64"]).unwrap();
        let mut names: Vec<_> = rows["macOS"].values().map(|s| s.to_string()).collect();
        names.sort();
        names
    };
    assert_eq!(mac_packages(&swapped), mac_packages(&guides.npm));
    assert_eq!(npm(swapped), Err("platform package"));
    assert_eq!(
        npm(exchange(&guides.npm, " arm64 ", " x64 ")),
        Err("platform package")
    );
    let row = guides
        .install
        .lines()
        .find(|line| line.starts_with("| macOS, Intel"))
        .unwrap();
    assert_eq!(
        install(guides.install.replace(row, &format!("{row}\n{row}"))),
        Err("duplicate row")
    );
    assert_eq!(
        install(guides.install.replace(&format!("{row}\n"), "")),
        Err("row count")
    );
    assert_eq!(
        npm(guides.npm.replace("| Platform |", "| Platform | other |")),
        Err("column count")
    );
    let prefix = guides.install.replacen(linux, "`x86_64-unknown-linux`", 1);
    assert_eq!(install(prefix.clone()), Err("system target"));
    assert_eq!(install(format!("{prefix}\n{linux}")), Err("system target"));
    let mut changed = guides.clone();
    changed.manifests.get_mut("veryn-linux-arm64-gnu").unwrap()["cpu"] = json!(["x64"]);
    assert_eq!(changed.check(), Err("manifest identity"));
}
