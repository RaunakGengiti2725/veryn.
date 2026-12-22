use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn setup(root: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["hooks", "init", "opencode", "--dir"])
        .arg(root)
        .args(flags)
        .output()
        .unwrap()
}

#[test]
fn project_plugin_preview_matches_install_and_preserves_existing_files() {
    let root = std::env::temp_dir().join(format!("veryn-open-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let target = root.join(".opencode/plugins/veryn.js");
    let preview = setup(&root, &["--print"]);
    assert!(preview.status.success());
    assert!(!target.exists());
    let code = std::str::from_utf8(&preview.stdout).unwrap();
    for clause in [
        "tool.execute.after",
        "veryn check --for-agent",
        ".cwd(directory)",
        "output.output",
        "edit",
        "write",
        "apply_patch",
    ] {
        assert!(code.contains(clause), "{clause}");
    }
    assert!(setup(&root, &[]).status.success());
    assert_eq!(fs::read(&target).unwrap(), preview.stdout);
    fs::write(&target, b"existing").unwrap();
    let again = setup(&root, &[]);
    assert_eq!(again.status.code(), Some(1));
    assert_eq!(again.stdout, preview.stdout);
    assert_eq!(fs::read(target).unwrap(), b"existing");
    assert_eq!(setup(&root, &["--global"]).status.code(), Some(64));
    assert_eq!(
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .args(["hook", "opencode"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(64)
    );
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn plugin_cannot_follow_either_directory_link() {
    for nested in [false, true] {
        let root =
            std::env::temp_dir().join(format!("veryn-plugin-{}-{nested}", std::process::id()));
        let outside = root.join("other");
        fs::create_dir_all(&outside).unwrap();
        let mut link = root.join(".opencode");
        if nested {
            fs::create_dir(&link).unwrap();
            link.push("plugins");
        }
        std::os::unix::fs::symlink(&outside, link).unwrap();
        assert_eq!(setup(&root, &[]).status.code(), Some(1));
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }
}
