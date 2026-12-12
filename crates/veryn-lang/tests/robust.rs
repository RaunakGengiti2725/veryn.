//! Inert synthetic input only. The index cannot return a verdict or partial symbols on error.
use proptest::{prelude::*, test_runner::RngSeed};
use veryn_core::{evidence::UnknownCause, id::RepoPath, snapshot::Language};
use veryn_lang::{
    frontend::{Outcome, UastFrontend},
    ts::TypeScript,
};

fn index(bytes: &[u8]) -> Outcome {
    let path = RepoPath::new("a.ts").unwrap();
    let indexed = TypeScript.analyze(&[(&path, bytes)]).remove(0);
    let lowered = veryn_lang::ts::lower::file(&path, bytes, |_| veryn_core::id::SiteKind::Call);
    assert_eq!(lowered.map(|result| result.symbols), indexed);
    indexed
}

#[test]
fn extensions_and_skips() {
    assert_eq!(TypeScript.language(), Language::TypeScript);
    for ext in [
        "ts", "mts", "cts", "js", "mjs", "cjs", "jsx", "tsx", "d.ts", "d.mts", "d.cts", "py",
    ] {
        let path = RepoPath::new(&format!("a.{ext}")).unwrap();
        let handled = matches!(ext, "ts" | "mts" | "cts");
        assert_eq!(TypeScript.handles(&path), handled);
        let result = TypeScript.analyze(&[(&path, b"const x = 1;")]).remove(0);
        if handled {
            assert!(result.is_ok())
        } else {
            assert_eq!(result, Err(UnknownCause::SkippedFile))
        }
    }
    assert_eq!(index(&[0xff]), Err(UnknownCause::SkippedFile));
    assert_eq!(
        index(&vec![b' '; 2 * 1024 * 1024 + 1]),
        Err(UnknownCause::SkippedFile)
    );
}

#[test]
fn diagnostics_discard_all_symbols_and_continue_batch() {
    let path = RepoPath::new("a.ts").unwrap();
    let results = TypeScript.analyze(&[
        (&path, b"f(); const = ;"),
        (&path, b"let a; let a;"),
        (&path, b"\xef\xbb\xbff();"),
    ]);
    assert_eq!(results[0], Err(UnknownCause::ParseError));
    assert_eq!(results[1], Err(UnknownCause::ParseError));
    assert_eq!(results[2].as_ref().unwrap().calls[0].start, 3);
}

proptest! {
    #![proptest_config(ProptestConfig {cases:256,rng_seed:RngSeed::Fixed(0xa7a),failure_persistence:None,..ProptestConfig::default()})]
    #[test]
    fn arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(),0..4096)) {
        let result = index(&bytes);
        if std::str::from_utf8(&bytes).is_err() {
            prop_assert_eq!(result,Err(UnknownCause::SkippedFile));
        } else {
            prop_assert_ne!(result,Err(UnknownCause::FrontendPanic));
        }
    }

    #[test]
    fn token_soup(tokens in prop::collection::vec(prop::sample::select(vec![
        "const","let","f","1","(",")","{","}",";","=>","=","function","async","await","x()","return","'hi'","class","[","]",":","?",".","<",">",",","/","!","α","\n"
    ]),0..120)) {
        let source = tokens.join(" ");
        prop_assert_ne!(index(source.as_bytes()),Err(UnknownCause::FrontendPanic));
        let broken = format!("const = ; {source}");
        prop_assert_eq!(index(broken.as_bytes()),Err(UnknownCause::ParseError));
    }
}
