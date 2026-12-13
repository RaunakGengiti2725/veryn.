//! Check indentation that the Python grammar accepts without a syntax error.
use tree_sitter::{Node, Tree};

#[derive(Clone, Copy, PartialEq)]
struct Indent {
    col: usize,
    alt: usize,
}

struct Layout<'a> {
    root: Node<'a>,
    bytes: &'a [u8],
}

impl Layout<'_> {
    // None denotes a continuation or another statement on the same line.
    fn indent(&self, n: Node<'_>) -> Option<Indent> {
        let start = n.start_byte() - n.start_position().column;
        let (mut col, mut alt) = (0, 0);
        let prefix = &self.bytes[start..n.start_byte()];
        for b in prefix {
            match b {
                b' ' => col += 1,
                b'\t' => col += 8 - col % 8,
                0x0c => {
                    (col, alt) = (0, 0);
                    continue;
                }
                _ => return None,
            }
            alt += 1;
        }
        if start > 0 {
            let prev = &self.bytes[..start - 1];
            let prev = prev.strip_suffix(b"\r").unwrap_or(prev);
            if prev.ends_with(b"\\")
                && !self
                    .root
                    .descendant_for_byte_range(prev.len() - 1, prev.len())
                    .is_some_and(|t| t.kind() == "comment")
            {
                return None;
            }
        }
        Some(Indent { col, alt })
    }

    fn container(&self, n: Node<'_>) -> Result<(), ()> {
        let mut cursor = n.walk();
        if n.children(&mut cursor)
            .any(|c| c.is_error() || c.is_missing())
        {
            return Ok(());
        }
        let mut statements = n.named_children(&mut cursor).filter(|c| !c.is_extra());
        if n.kind() == "module" {
            for stmt in statements {
                if self.indent(stmt).is_some_and(|i| i.col != 0) {
                    return Err(());
                }
            }
            return Ok(());
        }
        let owner = n.parent().ok_or(())?;
        // Recovery can move a malformed body into an ERROR beside an empty
        // block. Keep its located diagnostic, but still visit nested blocks.
        if owner.has_error()
            && owner
                .children(&mut owner.walk())
                .any(|c| c != n && (c.is_error() || c.is_missing() || c.has_error()))
        {
            return Ok(());
        }
        let first = statements.next().ok_or(())?;
        // The colon can be on a later line than the start of a multiline header.
        let inline = n
            .prev_sibling()
            .is_some_and(|p| p.end_position().row == first.start_position().row);
        let header = self.indent(owner).ok_or(())?;
        let mut level = None;
        let mut last = None;
        for stmt in std::iter::once(first).chain(statements) {
            match self.indent(stmt) {
                Some(i) => {
                    if inline
                        || i.col <= header.col
                        || i.alt <= header.alt
                        || level.is_some_and(|l| l != i)
                    {
                        return Err(());
                    }
                    level = Some(i);
                }
                None if !inline
                    && last != Some(stmt.start_position().row)
                    && !stmt
                        .prev_sibling()
                        .is_some_and(|s| s.kind() == "line_continuation") =>
                {
                    return Err(());
                }
                None => {}
            }
            last = Some(stmt.end_position().row);
        }
        Ok(())
    }

    fn node(&self, n: Node<'_>) -> Result<(), ()> {
        match n.kind() {
            "module" | "block" => self.container(n),
            // A clause dedented past its owner can recover as an orphan keyword.
            "ERROR" => {
                let mut leaf = n;
                while let Some(child) = leaf.child(0) {
                    leaf = child;
                }
                if matches!(leaf.kind(), "elif" | "else" | "except" | "finally") {
                    return Err(());
                }
                Ok(())
            }
            "elif_clause"
            | "else_clause"
            | "except_clause"
            | "except_group_clause"
            | "finally_clause" => {
                let parent = n.parent().ok_or(())?;
                if self.indent(n).ok_or(())? != self.indent(parent).ok_or(())? {
                    return Err(());
                }
                Ok(())
            }
            "decorated_definition" => {
                let expected = self.indent(n).ok_or(())?;
                for child in n.named_children(&mut n.walk()).filter(|c| !c.is_extra()) {
                    if self.indent(child) != Some(expected) {
                        return Err(());
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

pub(super) fn valid(tree: &Tree, bytes: &[u8]) -> bool {
    let layout = Layout {
        root: tree.root_node(),
        bytes,
    };
    let mut at_indent = true;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\r' if bytes.get(i + 1) != Some(&b'\n') => return false,
            b'\n' => at_indent = true,
            b' ' | b'\t' | 0x0c => {}
            // CPython can take indentation from a continuation-only line
            // where the grammar keeps the previous statement's block.
            b'\\'
                if at_indent
                    && layout
                        .root
                        .descendant_for_byte_range(i, i + 1)
                        .is_some_and(|t| t.kind() == "line_continuation") =>
            {
                return false;
            }
            _ => at_indent = false,
        }
    }
    let mut cursor = tree.walk();
    loop {
        if layout.node(cursor.node()).is_err() {
            return false;
        }
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return true;
                }
            }
        }
    }
}
