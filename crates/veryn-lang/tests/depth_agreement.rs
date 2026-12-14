use std::{fs, path::Path};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
};
use veryn_lang::ts::{
    depth::{DEPTH_CAP, function_depths, over_cap},
    lower,
};

fn agree(name: &str, bytes: &[u8]) -> Vec<u32> {
    let path = RepoPath::new(name).unwrap();
    let measured = function_depths(&path, bytes);
    let lowered = lower::file(&path, bytes, |_| SiteKind::Call);
    assert_eq!(measured.as_ref().err(), lowered.as_ref().err(), "{name}");
    let Ok(output) = lowered else {
        eprintln!("{name}: {:?}", measured.err());
        return vec![];
    };
    let measured = measured.unwrap();
    assert!(
        measured
            .iter()
            .map(|(key, _)| key)
            .eq(output.symbols.functions.iter().map(|f| &f.key)),
        "{name}"
    );
    for (key, depth) in &measured {
        assert_eq!(
            over_cap(*depth),
            output.module.coverage().not_lowered.get(key) == Some(&UnknownCause::DepthCap),
            "{name} {key:?}: {depth}"
        );
    }
    measured.into_iter().map(|(_, d)| d).collect()
}

fn walk(root: &Path, dir: &Path, counts: &mut [usize; 3]) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            walk(root, &path, counts);
        } else if path.extension().is_some_and(|e| e == "ts") {
            let depths = agree(
                path.strip_prefix(root).unwrap().to_str().unwrap(),
                &fs::read(&path).unwrap(),
            );
            counts[0] += 1;
            counts[1] += usize::from(!depths.is_empty());
            counts[2] += depths.len();
        }
    }
}

#[test]
fn function_depth_agrees_with_lowering_depth_cap() {
    let mut outcomes = [false; 2];
    for n in 61..=63 {
        let code = format!(
            "function deep(){{return {}1{};}}",
            "(".repeat(n),
            ")".repeat(n)
        );
        let depths = agree("deep.ts", code.as_bytes());
        eprintln!("{n}: {depths:?}");
        assert_eq!(depths.last(), Some(&(n as u32 + 2)));
        outcomes[usize::from(over_cap(*depths.last().unwrap()))] = true;
    }
    assert_eq!(outcomes, [true, true]);
    let expr = format!("{}1{}", "(".repeat(63), ")".repeat(63));
    for code in [
        format!("function outer(){{function inner(){{return {expr};}}}}"),
        format!("const arrow = () => {{return {expr};}};"),
        format!("class C {{ method(){{return {expr};}} }}"),
    ] {
        let depths = agree("nested.ts", code.as_bytes());
        assert!(depths.last().unwrap() >= &DEPTH_CAP);
        assert!(depths[..depths.len() - 1].iter().all(|&d| d < DEPTH_CAP));
    }
    let root = Path::new("../../fixtures/ts");
    let mut counts = [0; 3];
    walk(root, root, &mut counts);
    eprintln!("files, indexed, keys: {counts:?}");
    assert!(counts[0] > 0 && counts[1] > 0);
}

#[test]
fn function_depth_errors_match_lowering() {
    for (name, bytes, cause) in [
        ("bad.ts", b"function {".to_vec(), UnknownCause::ParseError),
        ("deep.ts", vec![b'('; 1025], UnknownCause::DepthCap),
        ("other.js", vec![], UnknownCause::SkippedFile),
    ] {
        assert!(agree(name, &bytes).is_empty());
        assert_eq!(
            function_depths(&RepoPath::new(name).unwrap(), &bytes),
            Err(cause)
        );
    }
}
