use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Grammar, Location, SyntaxIndex, index, index_batch};

const JAVA: &str =
    "class Palette {\n    void draw() {\n        String label = \"é😀\"; paint(7);\n    }\n}\n";

fn check_paint(source: &str, syntax: &SyntaxIndex) {
    let [call] = syntax.calls.as_slice() else {
        panic!("expected one syntax call, got {:?}", syntax.calls);
    };
    assert_eq!(call.name.as_deref(), Some("paint"));
    assert_eq!(&source.as_bytes()[call.span.clone()], b"paint(7)");

    let (before, _) = source.split_once("paint(7)").unwrap();
    let (_, prefix) = before.rsplit_once('\n').unwrap();
    let expected = Location {
        offset: before.len(),
        line: before.bytes().filter(|&b| b == b'\n').count() + 1,
        column: prefix.len() + 1,
    };
    assert_eq!(call.span.start, expected.offset);
    assert_eq!(call.location, expected);
    let scalar_column = prefix.chars().count() + 1;
    if prefix.is_ascii() {
        assert_eq!(call.location.column, scalar_column);
    } else {
        assert_ne!(call.location.column, scalar_column);
    }
}

#[test]
fn syntax_java_coordinates_utf8() {
    let path = RepoPath::new("Palette.java").unwrap();
    let ascii = JAVA.replace("é😀", "ab");
    for lf in [JAVA, ascii.as_str()] {
        let crlf = lf.replace('\n', "\r\n");
        let first = index(Grammar::Java, &path, lf.as_bytes()).unwrap();
        let second = index(Grammar::Java, &path, crlf.as_bytes()).unwrap();
        check_paint(lf, &first);
        check_paint(&crlf, &second);
        let a = &first.calls[0].location;
        let b = &second.calls[0].location;
        assert_eq!(b.offset, a.offset + a.line - 1);
        assert_eq!(b.line, a.line);
        assert_eq!(b.column, a.column);
    }
}

#[test]
fn syntax_java_coordinates_batch() {
    let palette = RepoPath::new("Palette.java").unwrap();
    let invalid = RepoPath::new("Invalid.java").unwrap();
    let other = RepoPath::new("other/Palette.java").unwrap();
    let ascii = JAVA.replace("é😀", "ab").replace('\n', "\r\n");
    let mut files = [
        (Grammar::Java, &palette, JAVA.as_bytes()),
        (Grammar::Java, &invalid, b"\xff".as_slice()),
        (Grammar::Java, &other, ascii.as_bytes()),
    ];
    for _ in 0..2 {
        let results = index_batch(&files);
        assert_eq!(results.len(), files.len());
        assert!(matches!(results[1], Err(UnknownCause::SkippedFile)));
        for i in [0, 2] {
            let (grammar, path, bytes) = files[i];
            let batched = results[i].as_ref().unwrap();
            check_paint(std::str::from_utf8(bytes).unwrap(), batched);
            let single = index(grammar, path, bytes).unwrap();
            assert_eq!(batched, &single);
        }
        files.reverse();
    }
}
