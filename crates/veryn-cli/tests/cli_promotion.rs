use std::{fs, path::Path};

#[test]
fn cli_promotion_only_in_test_support() {
    // This scan includes its own source, so assemble the needles at compile time.
    let symbols = [
        concat!("analyze_project_", "promoted"),
        concat!("Pro", "motion"),
        concat!("explicit", "("),
        concat!(".run", " ="),
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let declaration = concat!(
        "#[cfg(test)]\n",
        "#[path = \"../tests/support/shared_fixture.rs\"]\n",
        "mod shared_fixture;\n",
    );
    let main = include_str!("../src/main.rs");
    assert_eq!(main.matches(declaration).count(), 1);
    let mut dirs = vec![root.to_path_buf()];
    let mut found = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let relative = path.strip_prefix(root).unwrap();
            if symbols.iter().any(|symbol| text.contains(symbol)) {
                found.push(relative.to_path_buf());
            }
            if relative.starts_with("src") {
                assert_eq!(
                    text.matches("tests/support").count(),
                    usize::from(relative == Path::new("src/main.rs")),
                    "{relative:?}"
                );
                let compact: String = text.split_whitespace().collect();
                for (prefix, attr) in compact.match_indices("#[path=") {
                    let tail = &compact[prefix + attr.len()..];
                    let (target, rest) = tail.split_once(']').unwrap();
                    if target.contains("tests/") {
                        assert!(compact[..prefix].ends_with("#[cfg(test)]"), "{relative:?}");
                        assert!(rest.starts_with("mod"), "{relative:?}");
                    }
                }
            }
        }
    }
    assert_eq!(found, [Path::new("tests/support/shared_fixture.rs")]);
}
