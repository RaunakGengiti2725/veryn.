use super::*;

#[test]
fn nested_receivers_use_classified_node_identity_even_after_return() {
    let path = RepoPath::new("a.ts").unwrap();
    let src = r"function f(){require('./x').a(require('./x').b());return; ((require('./x') as any)).\u0063();}";
    let count = std::cell::Cell::new(0usize);
    let (out, members) = file_with_members(&path, src.as_bytes(), move |_| {
        let i = count.get();
        count.set(i + 1);
        if i.is_multiple_of(2) {
            SiteKind::Guard
        } else {
            SiteKind::Call
        }
    })
    .unwrap();
    assert_eq!(members.len(), 3);
    for (i, name) in [(0, "a"), (2, "b"), (4, "c")] {
        let outer = &out.symbols.calls[i].site;
        let inner = &out.symbols.calls[i + 1].site;
        assert_eq!(outer.kind(), SiteKind::Guard);
        assert_eq!(inner.kind(), SiteKind::Call);
        assert_eq!(members[outer], (inner.clone(), name.to_owned()));
    }
}
