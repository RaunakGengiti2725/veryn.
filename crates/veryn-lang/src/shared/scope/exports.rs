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

pub(crate) fn valid_source(raw: &str) -> bool {
    raw.len() >= 2 && !raw.contains('\\')
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Process this direct child normally, ignoring its wrapper and siblings.
    Keep(usize),
    /// Neither a local declaration nor a value use.
    Erase,
}

pub(crate) fn classify(
    ops: &[Operation],
    children: &[Vec<usize>],
    p: usize,
    source: &str,
) -> Option<Form> {
    if ops[p].syntax != "export_statement" || ops[p].parent != Some(0) {
        return None;
    }
    if let Some(f) = function(ops, children, p) {
        return Some(Form::Keep(f));
    }
    let syntax = |i: usize| ops[i].syntax.as_str();
    let parts = |i: usize| {
        children[i]
            .iter()
            .copied()
            .filter(|&j| syntax(j) != "comment")
            .collect::<Vec<_>>()
    };
    let items = parts(p);
    let (&keyword, rest) = items.split_first()?;
    if syntax(keyword) != "export" {
        return None;
    }
    if let &[d] = rest
        && matches!(
            syntax(d),
            "lexical_declaration"
                | "variable_declaration"
                | "class_declaration"
                | "abstract_class_declaration"
                | "interface_declaration"
                | "type_alias_declaration"
                | "enum_declaration"
        )
    {
        if children[d].iter().any(|&j| syntax(j) == "decorator") {
            return None;
        }
        return Some(Form::Keep(d));
    }
    let rest = match rest {
        [body @ .., end] if syntax(*end) == ";" => body,
        _ => rest,
    };
    if let &[k, id] = rest
        && syntax(k) == "default"
        && syntax(id) == "identifier"
    {
        return Some(Form::Keep(id));
    }
    let (clause, from) = match rest {
        [body @ .., k, s]
            if syntax(*k) == "from"
                && syntax(*s) == "string"
                && !children[*s].iter().any(|&j| syntax(j) == "ERROR")
                && valid_source(&source[ops[*s].span.clone()]) =>
        {
            (body, true)
        }
        _ => (rest, false),
    };
    let c = match *clause {
        [c] if from && syntax(c) == "*" => return Some(Form::Erase),
        [c] if from && syntax(c) == "namespace_export" => {
            let ns = parts(c);
            let &[star, k, id] = ns.as_slice() else {
                return None;
            };
            return ((syntax(star), syntax(k), syntax(id)) == ("*", "as", "identifier"))
                .then_some(Form::Erase);
        }
        [c] => c,
        [k, c] if syntax(k) == "type" => c,
        _ => return None,
    };
    if syntax(c) != "export_clause" {
        return None;
    }
    let list = parts(c);
    let &[open, ref specs @ .., close] = list.as_slice() else {
        return None;
    };
    if (syntax(open), syntax(close)) != ("{", "}") {
        return None;
    }
    for (n, &s) in specs.iter().enumerate() {
        if n % 2 == 1 {
            if syntax(s) != "," {
                return None;
            }
            continue;
        }
        if syntax(s) != "export_specifier" {
            return None;
        }
        let tokens = parts(s);
        match *tokens.as_slice() {
            [id] if syntax(id) == "identifier" => {}
            [id, k, a]
                if syntax(id) == "identifier"
                    && syntax(k) == "as"
                    && matches!(syntax(a), "identifier" | "default") => {}
            [t, id] if syntax(t) == "type" && syntax(id) == "identifier" => {}
            [t, id, k, a]
                if (syntax(t), syntax(id), syntax(k), syntax(a))
                    == ("type", "identifier", "as", "identifier") => {}
            _ => return None,
        }
    }
    Some(Form::Erase)
}
