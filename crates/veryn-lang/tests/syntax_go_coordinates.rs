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

#[test]
fn syntax_go_coordinates_qualified_spans() {
    use veryn_lang::universal::Location;

    fn location(source: &str, offset: usize) -> Location {
        let before = &source[..offset];
        Location {
            offset,
            line: before.matches('\n').count() + 1,
            column: before.rsplit('\n').next().unwrap().len() + 1,
        }
    }

    let path = RepoPath::new("palette.go").unwrap();
    let call_text = "brush.paint(7)";
    for nl in ["\n", "\r\n"] {
        let prefix = format!("package palette{nl}// draw brush.paint(7){nl}");
        let body = format!("func draw() {{{nl}  _ = \"é😀 brush.paint(7)\"; ");
        for (tail, has_calls) in [
            ("brush.paint(7); brush.paint(7)", true),
            ("_ = 7; _ = 7", false),
        ] {
            let definition = format!("{body}{tail}{nl}}}");
            let source = format!("{prefix}{definition}{nl}");
            let syntax = index(Grammar::Go, &path, source.as_bytes()).unwrap();
            let [draw] = syntax.definitions.as_slice() else {
                panic!("expected one Go definition, found {:?}", syntax.definitions);
            };
            let start = prefix.len();
            assert_eq!(draw.key.qualified_symbol(), "draw");
            assert_eq!(draw.span, start..start + definition.len());
            assert_eq!(draw.location, location(&source, start + "func ".len()));

            if !has_calls {
                assert!(syntax.calls.is_empty());
                continue;
            }
            let [first, second] = syntax.calls.as_slice() else {
                panic!("expected two Go calls, found {:?}", syntax.calls);
            };
            assert_ne!(first.key, second.key);
            let a = start + body.len();
            let b = a + call_text.len() + "; ".len();
            for (call, offset, ordinal) in [(first, a, 0), (second, b, 1)] {
                assert_eq!(call.name.as_deref(), Some("paint"));
                assert_eq!(call.qualifier.as_deref(), Some("brush"));
                assert_eq!(call.key.ordinal(), ordinal);
                assert_eq!(&source[call.span.clone()], call_text);
                assert_eq!(call.span, offset..offset + call_text.len());
                assert_eq!(call.location, location(&source, offset + "brush.".len()));
            }
        }
    }
}
