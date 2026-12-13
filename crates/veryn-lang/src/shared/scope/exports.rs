use super::super::Operation;

pub(crate) fn function(ops: &[Operation], children: &[Vec<usize>], p: usize) -> Option<usize> {
    if ops[p].syntax != "export_statement" || ops[p].parent != Some(0) {
        return None;
    }
    let mut children = children[p]
        .iter()
        .copied()
        .filter(|&j| ops[j].syntax != "comment");
    if ops[children.next()?].syntax != "export" {
        return None;
    }
    let mut f = children.next()?;
    if ops[f].syntax == "default" {
        f = children.next()?;
    }
    (ops[f].syntax == "function_declaration" && children.next().is_none()).then_some(f)
}
