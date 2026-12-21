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

#[test]
fn syntax_java_coordinates_qualified_spans() {
    fn location(source: &str, offset: usize) -> Location {
        let before = &source[..offset];
        Location {
            offset,
            line: before.bytes().filter(|&b| b == b'\n').count() + 1,
            column: before.rsplit('\n').next().unwrap().len() + 1,
        }
    }

    let path = RepoPath::new("Palette.java").unwrap();
    let expression = "brush.paint(7)";
    for nl in ["\n", "\r\n"] {
        let prefix = format!("class Palette {{{nl}  // draw brush.paint(7){nl}  ");
        for statements in [" brush.paint(7); brush.paint(7);", ""] {
            let method = format!(
                "void draw() {{{nl}    String s = \"é😀 brush.paint(7)\";{statements}{nl}  }}"
            );
            let source = format!("{prefix}{method}{nl}}}{nl}");
            let syntax = index(Grammar::Java, &path, source.as_bytes()).unwrap();
            let [draw] = syntax.definitions.as_slice() else {
                panic!("expected one definition, got {:?}", syntax.definitions);
            };
            assert_eq!(draw.key.qualified_symbol(), "draw");
            assert_eq!(draw.span, prefix.len()..prefix.len() + method.len());
            assert_eq!(
                draw.location,
                location(&source, prefix.len() + "void ".len())
            );

            if statements.is_empty() {
                assert!(syntax.calls.is_empty(), "{:?}", syntax.calls);
                continue;
            }

            // The first two matches are in the comment and the string literal.
            let starts: Vec<_> = source.match_indices(expression).map(|(i, _)| i).collect();
            let [_, _, first, second] = starts[..] else {
                panic!("expected four occurrences, got {starts:?}");
            };
            assert_eq!(syntax.calls.len(), 2);
            assert_ne!(syntax.calls[0].key, syntax.calls[1].key);
            for (ordinal, start) in [first, second].into_iter().enumerate() {
                let call = &syntax.calls[ordinal];
                assert_eq!(call.name.as_deref(), Some("paint"));
                assert_eq!(call.qualifier.as_deref(), Some("brush"));
                assert_eq!(call.key.ordinal(), ordinal as u32);
                assert_eq!(&source[call.span.clone()], expression);
                assert_eq!(call.span, start..start + expression.len());
                assert_eq!(call.location, location(&source, start + "brush.".len()));
            }
        }
    }
}

#[test]
fn syntax_java_coordinates_revisions() {
    let path = RepoPath::new("Palette.java").unwrap();
    let crlf = JAVA.replace('\n', "\r\n");
    let mut files = [
        (Grammar::Java, &path, JAVA.as_bytes()),
        (Grammar::Java, &path, b"broken(".as_slice()),
        (Grammar::Java, &path, b"\xff".as_slice()),
        (Grammar::Java, &path, crlf.as_bytes()),
        (Grammar::Java, &path, JAVA.as_bytes()),
    ];
    for reversed in [false, true] {
        if reversed {
            files.reverse();
        }
        let expected: Vec<_> = files
            .iter()
            .map(|&(grammar, path, bytes)| index(grammar, path, bytes))
            .collect();
        let mut results = index_batch(&files);
        assert_eq!(results.len(), files.len());
        assert_eq!(results, expected, "reversed={reversed}");

        // Check the same revisions by their original slot in both orders.
        if reversed {
            results.reverse();
        }
        let fragment = results[1].as_ref().unwrap();
        assert!(!fragment.complete);
        assert_eq!(fragment.diagnostics[0].cause, UnknownCause::ParseError);
        assert!(fragment.calls.is_empty());
        assert_eq!(results[2], Err(UnknownCause::SkippedFile));
        for (slot, source) in [(0, JAVA), (3, crlf.as_str()), (4, JAVA)] {
            let syntax = results[slot].as_ref().unwrap();
            assert!(syntax.complete);
            check_paint(source, syntax);
        }
        assert_eq!(results[0], results[4]);
        let lf_call = &results[0].as_ref().unwrap().calls[0].location;
        let crlf_call = &results[3].as_ref().unwrap().calls[0].location;
        assert_eq!(crlf_call.offset, lf_call.offset + 2);
        assert_eq!(crlf_call.line, lf_call.line);
        assert_eq!(crlf_call.column, lf_call.column);
    }
}
