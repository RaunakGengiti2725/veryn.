use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Grammar, SyntaxIndex, index, index_batch};

const SOURCE: &str = "package palette\nfunc draw() {\n\t_ = \"é😀\"; paint(7)\n}\n";

fn check_paint(path: &RepoPath, source: &str) -> SyntaxIndex {
    let syntax = index(Grammar::Go, path, source.as_bytes()).unwrap();
    let [call] = syntax.calls.as_slice() else {
        panic!("expected one Go call, found {:?}", syntax.calls);
    };
    assert_eq!(call.name.as_deref(), Some("paint"));
    assert_eq!(&source[call.span.clone()], "paint(7)");

    let (before, _) = source.split_once("paint(7)").unwrap();
    let (_, prefix) = before.rsplit_once('\n').unwrap();
    assert_eq!(call.location.offset, before.len());
    assert_eq!(call.location.line, 3);
    assert_eq!(call.location.column, prefix.len() + 1);
    let scalar_column = prefix.chars().count() + 1;
    if prefix.is_ascii() {
        assert_eq!(call.location.column, scalar_column);
    } else {
        assert_ne!(call.location.column, scalar_column);
    }
    syntax
}

#[test]
fn syntax_go_coordinates_utf8() {
    let path = RepoPath::new("palette.go").unwrap();
    let ascii = SOURCE.replace("é😀", "ab");
    for source in [SOURCE, &ascii] {
        let lf = check_paint(&path, source);
        let crlf = check_paint(&path, &source.replace('\n', "\r\n"));
        let a = &lf.calls[0].location;
        let b = &crlf.calls[0].location;
        let newlines = source
            .split_once("paint(7)")
            .unwrap()
            .0
            .matches('\n')
            .count();
        assert_eq!(b.offset, a.offset + newlines);
        assert_eq!(b.column, a.column);
    }
}

#[test]
fn syntax_go_coordinates_batch() {
    let palette = RepoPath::new("palette.go").unwrap();
    let invalid = RepoPath::new("invalid.go").unwrap();
    let other = RepoPath::new("other.go").unwrap();
    let ascii = SOURCE.replace("é😀", "ab");
    for ending in ["\n", "\r\n"] {
        let first = SOURCE.replace('\n', ending);
        let last = ascii.replace('\n', ending);
        let mut files = [
            (Grammar::Go, &palette, first.as_bytes()),
            (Grammar::Go, &invalid, &[0xff]),
            (Grammar::Go, &other, last.as_bytes()),
        ];
        let mut expected = [
            Ok(check_paint(&palette, &first)),
            Err(UnknownCause::SkippedFile),
            Ok(check_paint(&other, &last)),
        ];
        assert_eq!(index_batch(&files), expected);
        files.reverse();
        expected.reverse();
        assert_eq!(index_batch(&files), expected);
    }
}
