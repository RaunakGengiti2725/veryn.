use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Grammar, SyntaxIndex, index, index_batch};

const UTF8: &str = "def draw\n  label = \"é😀\"; paint(7)\nend\n";
const ASCII: &str = "def draw\n  label = \"ab\"; paint(7)\nend\n";

fn check_call(source: &str, syntax: &SyntaxIndex) {
    assert_eq!(syntax.grammar, Grammar::Ruby);
    let [call] = syntax.calls.as_slice() else {
        panic!("expected one Ruby call, got {:?}", syntax.calls);
    };
    assert_eq!(call.name.as_deref(), Some("paint"));
    assert_eq!(&source.as_bytes()[call.span.clone()], b"paint(7)");

    let offset = source.find("paint(7)").unwrap();
    let (_, prefix) = source[..offset].rsplit_once('\n').unwrap();
    assert_eq!(call.location.offset, offset);
    assert_eq!(call.location.line, 2);
    assert_eq!(call.location.column, prefix.len() + 1);
    let scalar_column = prefix.chars().count() + 1;
    if source.is_ascii() {
        assert_eq!(call.location.column, scalar_column);
    } else {
        assert_ne!(call.location.column, scalar_column);
    }
}

#[test]
fn syntax_ruby_coordinates_utf8() {
    let path = RepoPath::new("palette.rb").unwrap();
    for source in [UTF8, ASCII] {
        let crlf = source.replace('\n', "\r\n");
        let lf_index = index(Grammar::Ruby, &path, source.as_bytes()).unwrap();
        let crlf_index = index(Grammar::Ruby, &path, crlf.as_bytes()).unwrap();
        check_call(source, &lf_index);
        check_call(&crlf, &crlf_index);

        let lf = &lf_index.calls[0].location;
        let cr = &crlf_index.calls[0].location;
        // Only the newline after the method header precedes the call.
        assert_eq!(cr.offset, lf.offset + 1);
        assert_eq!(cr.column, lf.column);
    }
}

#[test]
fn syntax_ruby_coordinates_batch() {
    let first = RepoPath::new("palette.rb").unwrap();
    let middle = RepoPath::new("invalid.rb").unwrap();
    let last = RepoPath::new("ascii.rb").unwrap();
    for ending in ["\n", "\r\n"] {
        let utf8 = UTF8.replace('\n', ending);
        let ascii = ASCII.replace('\n', ending);
        let left = index(Grammar::Ruby, &first, utf8.as_bytes()).unwrap();
        let right = index(Grammar::Ruby, &last, ascii.as_bytes()).unwrap();
        check_call(&utf8, &left);
        check_call(&ascii, &right);
        assert_ne!(left.calls[0].location, right.calls[0].location);

        let mut files = [
            (Grammar::Ruby, &first, utf8.as_bytes()),
            (Grammar::Ruby, &middle, &[0xff]),
            (Grammar::Ruby, &last, ascii.as_bytes()),
        ];
        let mut expected = [Ok(left), Err(UnknownCause::SkippedFile), Ok(right)];
        assert_eq!(index_batch(&files), expected);
        files.reverse();
        expected.reverse();
        assert_eq!(index_batch(&files), expected);
    }
}

#[test]
fn syntax_ruby_coordinates_qualified_spans() {
    use veryn_lang::universal::Location;

    let path = RepoPath::new("palette.rb").unwrap();
    let call_text = "brush.paint(7)";
    for newline in ["\n", "\r\n"] {
        let comment = format!("# draw {call_text}{newline}");
        let label = format!("  s = \"é😀 {call_text}\"");
        for tail in ["; brush.paint(7); brush.paint(7)", ""] {
            let method = format!("def draw{newline}{label}{tail}{newline}end");
            let source = format!("{comment}{method}{newline}");
            let syntax = index(Grammar::Ruby, &path, source.as_bytes()).unwrap();
            let location = |offset: usize| {
                let prefix = &source[..offset];
                Location {
                    offset,
                    line: prefix.matches('\n').count() + 1,
                    column: prefix.rsplit_once('\n').unwrap().1.len() + 1,
                }
            };

            let [draw] = syntax.definitions.as_slice() else {
                panic!("expected one draw definition");
            };
            assert_eq!(draw.key.qualified_symbol(), "draw");
            assert_eq!(draw.span, comment.len()..comment.len() + method.len());
            assert_eq!(draw.location, location(comment.len() + "def ".len()));

            if tail.is_empty() {
                assert!(syntax.calls.is_empty());
                continue;
            }
            let [first, second] = syntax.calls.as_slice() else {
                panic!("expected two qualified calls");
            };
            assert_ne!(first.key, second.key);
            assert_eq!([first.key.ordinal(), second.key.ordinal()], [0, 1]);

            // The comment and the label contain the same text as the two calls.
            let starts: Vec<_> = source.match_indices(call_text).map(|(i, _)| i).collect();
            let [_, _, left, right] = starts[..] else {
                panic!("expected four occurrences");
            };
            for (call, start) in [(first, left), (second, right)] {
                assert_eq!(call.qualifier.as_deref(), Some("brush"));
                assert_eq!(call.name.as_deref(), Some("paint"));
                assert_eq!(&source[call.span.clone()], call_text);
                assert_eq!(call.span, start..start + call_text.len());
                assert_eq!(call.location, location(start + "brush.".len()));
            }
        }
    }
}

#[test]
fn syntax_ruby_coordinates_revisions() {
    use veryn_lang::universal::Location;

    const METHOD: &str = "def draw\n  label = <<TEXT\nordinary text\nTEXT\n  paint(7)\nend\n";
    let path = RepoPath::new("palette.rb").unwrap();
    let truncated = METHOD.split_once(" text").unwrap().0;
    let crlf = METHOD.replace('\n', "\r\n");
    let revisions = [
        METHOD.as_bytes(),
        truncated.as_bytes(),
        crlf.as_bytes(),
        &[0xff],
        UTF8.as_bytes(),
        METHOD.as_bytes(),
    ];
    let mut files = revisions.map(|bytes| (Grammar::Ruby, &path, bytes));
    let expected = files.map(|(grammar, path, bytes)| index(grammar, path, bytes));

    for (slot, offset) in [(0, 47), (2, 51), (5, 47)] {
        let syntax = expected[slot].as_ref().unwrap();
        assert!(syntax.complete);
        let [call] = syntax.calls.as_slice() else {
            panic!("expected one call at revision {slot}");
        };
        assert_eq!(call.name.as_deref(), Some("paint"));
        assert_eq!(&revisions[slot][call.span.clone()], b"paint(7)");
        assert_eq!(call.span, offset..offset + b"paint(7)".len());
        assert_eq!(
            call.location,
            Location {
                offset,
                line: 5,
                column: 3,
            }
        );
    }
    assert!(!expected[1].as_ref().unwrap().complete);
    assert_eq!(expected[3], Err(UnknownCause::SkippedFile));
    let utf8 = expected[4].as_ref().unwrap();
    assert!(utf8.complete);
    check_call(UTF8, utf8);
    assert_eq!(expected[5], expected[0]);

    let forward = index_batch(&files);
    assert_eq!(forward.len(), files.len());
    assert_eq!(forward, expected);

    files.reverse();
    let expected = files.map(|(grammar, path, bytes)| index(grammar, path, bytes));
    let reverse = index_batch(&files);
    assert_eq!(reverse.len(), files.len());
    assert_eq!(reverse, expected);
}
