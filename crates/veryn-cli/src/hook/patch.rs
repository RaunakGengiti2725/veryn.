use veryn_core::id::RepoPath;

#[derive(Debug, PartialEq)]
pub(super) enum PatchPath {
    Added(RepoPath),
    Updated(RepoPath),
    MovedTo(RepoPath),
    Deleted(RepoPath),
}

#[derive(Debug)]
pub(super) struct PatchError;

pub(super) fn patch_paths(text: &str) -> Result<Vec<PatchPath>, PatchError> {
    let mut lines = text.lines().skip_while(|line| line.trim().is_empty());
    if lines.next().map(str::trim) != Some("*** Begin Patch") {
        return Err(PatchError);
    }
    let mut paths = Vec::new();
    let mut can_move = false;
    while let Some(line) = lines.next() {
        if line.trim() == "*** End Patch" {
            return if paths.is_empty() || lines.any(|s| !s.trim().is_empty()) {
                Err(PatchError)
            } else {
                Ok(paths)
            };
        }
        // A leading space is a context line, even if the text looks like a header.
        let after_update = std::mem::take(&mut can_move);
        let Some(header) = line.strip_prefix("*** ") else {
            continue;
        };
        if header == "End of File" || header.starts_with("Environment ID: ") {
            continue;
        }
        let (kind, name) = header.split_once(": ").ok_or(PatchError)?;
        if name.chars().any(char::is_control)
            || name.as_bytes().get(1) == Some(&b':')
                && name.starts_with(|c: char| c.is_ascii_alphabetic())
                && name[2..].starts_with('/')
        {
            return Err(PatchError);
        }
        let path = RepoPath::new(name).map_err(|_| PatchError)?;
        paths.push(match kind {
            "Add File" => PatchPath::Added(path),
            "Update File" => {
                can_move = true;
                PatchPath::Updated(path)
            }
            "Move to" if after_update => PatchPath::MovedTo(path),
            "Delete File" => PatchPath::Deleted(path),
            _ => return Err(PatchError),
        });
    }
    Err(PatchError)
}

#[cfg(test)]
mod tests {
    use super::{PatchPath::*, *};

    #[test]
    fn codex_patch_headers() {
        let path = |s| RepoPath::new(s).unwrap();
        let input = "\n *** Begin Patch \r\n*** Environment ID: sample\r\n*** Update File: a.ts\r\n*** Move to: b.ts\r\n *** Add File: evil.ts\r\n+*** Delete File: b.ts\r\n-*** Update File: x\r\n*** End of File\r\n*** Add File: new file.ts\r\n+text\r\n*** Delete File: old.ts\r\n*** End Patch\r\n";
        assert_eq!(
            patch_paths(input).unwrap(),
            [
                Updated(path("a.ts")),
                MovedTo(path("b.ts")),
                Added(path("new file.ts")),
                Deleted(path("old.ts"))
            ]
        );
        for bad in ["/x", "C:/x", "x/../y", "x\\y", "x\0", "x\t", "", "./x"] {
            assert!(
                patch_paths(&format!(
                    "*** Begin Patch\n*** Update File: {bad}\n*** End Patch"
                ))
                .is_err()
            );
        }
        for bad in [
            "*** Move to: y",
            "*** Update File: a\n@@\n*** Move to: b",
            "*** Other: x",
            "*** Delete File: x\n*** Bad",
        ] {
            assert!(patch_paths(&format!("*** Begin Patch\n{bad}\n*** End Patch")).is_err());
        }
        assert!(patch_paths("*** Begin Patch\n*** Update File: a").is_err());
        assert!(patch_paths("*** Update File: a\n*** End Patch").is_err());
    }
}
