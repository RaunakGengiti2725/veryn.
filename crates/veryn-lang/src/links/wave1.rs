pub(super) use super::extract::{children, field};
use super::{Client, Route, extract::text, paths};
use std::collections::BTreeMap;
pub(super) use tree_sitter::Node;

pub(super) type Output = (Vec<Route>, Vec<Client>);

pub(super) fn walk(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut stack = vec![root];
    std::iter::from_fn(move || {
        let n = stack.pop()?;
        stack.extend(children(n).into_iter().rev());
        Some(n)
    })
}

pub(super) fn ancestors(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::successors(n.parent(), Node::parent)
}

pub(super) fn arguments(n: Node<'_>) -> Vec<Node<'_>> {
    field(n, "arguments")
        .map(children)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|arg| {
            if arg.kind() == "argument" {
                children(arg).last().copied()
            } else {
                Some(arg)
            }
        })
        .collect()
}

pub(super) fn is_verb(s: &str) -> bool {
    matches!(s, "get" | "post" | "put" | "patch" | "delete")
}

pub(super) struct File<'a> {
    pub root: Node<'a>,
    path: &'a str,
    source: &'a str,
    bindings: BTreeMap<(usize, &'a str), (usize, &'static str)>,
    pub out: Output,
}

impl<'a> File<'a> {
    pub fn new(root: Node<'a>, path: &'a str, source: &'a str) -> Self {
        Self {
            root,
            path,
            source,
            bindings: BTreeMap::new(),
            out: Output::default(),
        }
    }
    pub fn raw(&self, n: Node<'_>) -> &'a str {
        text(n, self.source)
    }
    pub fn name(&self, n: Node<'_>, key: &str) -> &'a str {
        field(n, key).map_or("", |v| self.raw(v))
    }
    pub fn identifier(&self, n: Node<'_>) -> &'a str {
        if n.kind() == "identifier" {
            self.raw(n)
        } else {
            ""
        }
    }
    pub fn bind(&mut self, n: Node<'_>, name: &'a str, kind: &'static str) {
        let scope = ancestors(n)
            .find(|p| {
                matches!(
                    p.kind(),
                    "block"
                        | "function_declaration"
                        | "method_declaration"
                        | "func_literal"
                        | "function_definition"
                        | "anonymous_function"
                        | "lambda_expression"
                        | "local_function_statement"
                        | "constructor_declaration"
                        | "class_declaration"
                        | "if_statement"
                        | "for_statement"
                )
            })
            .map_or(self.root.id(), |s| s.id());
        self.bindings.insert((scope, name), (n.id(), kind));
    }
    pub fn lookup(&self, id: Node<'_>) -> Option<(usize, &'static str)> {
        ancestors(id).find_map(|s| self.bindings.get(&(s.id(), self.raw(id))).copied())
    }
    pub fn is(&self, id: Node<'_>, name: &str, kind: &str) -> bool {
        self.raw(id) == name && self.lookup(id).is_some_and(|(_, k)| k == kind)
    }

    // Only grammar-recognized substitutions may become a segment marker.
    fn string(&self, n: Node<'_>) -> Option<String> {
        let raw = self.raw(n);
        if raw.contains(['\\', '\0'])
            || !matches!(
                n.kind(),
                "interpreted_string_literal"
                    | "raw_string_literal"
                    | "string_literal"
                    | "verbatim_string_literal"
                    | "interpolated_string_expression"
                    | "string"
                    | "encapsed_string"
            )
        {
            return None;
        }
        let quote = raw.find(['"', '\'', '`'])?;
        if !matches!(&raw[..quote], "" | "@" | "$" | "$@" | "@$")
            || raw[quote..].starts_with("\"\"\"")
        {
            return None;
        }
        let mut start = n.start_byte() + quote + 1;
        let mut value = String::new();
        for part in children(n) {
            if matches!(
                part.kind(),
                "interpolation"
                    | "variable_name"
                    | "member_access_expression"
                    | "subscript_expression"
                    | "dynamic_variable_name"
            ) {
                let end = part.start_byte();
                let braces = usize::from(
                    n.kind() == "encapsed_string"
                        && self.source.get(end - 1..end) == Some("{")
                        && self.source[part.end_byte()..].starts_with('}'),
                );
                value.push_str(self.source.get(start..end - braces)?);
                start = part.end_byte() + braces;
                value.push('\0');
            } else if !matches!(
                part.kind(),
                "interpreted_string_literal_content"
                    | "raw_string_literal_content"
                    | "string_fragment"
                    | "string_literal_content"
                    | "string_content"
                    | "interpolation_start"
                    | "interpolation_quote"
            ) {
                return None;
            }
        }
        value.push_str(self.source.get(start..n.end_byte() - 1)?);
        if raw[..quote].contains('@') {
            value = value.replace("\"\"", "\"")
        }
        Some(value)
    }
    pub fn literal(&self, n: Node<'_>) -> Option<String> {
        self.string(n).filter(|s| !s.contains('\0'))
    }
    fn at(&self, n: Node<'_>) -> String {
        let p = n.start_position();
        format!("{}:{}:{}", self.path, p.row + 1, p.column + 1)
    }
    pub fn client(&mut self, n: Node<'_>, method: Option<String>, url: Node<'_>) {
        let path = self.string(url).and_then(|s| paths::client_path(&s));
        let (status, cause) = status(&method, &path, false);
        self.out.1.push(Client {
            at: self.at(n),
            method: method.unwrap_or_default().to_ascii_uppercase(),
            path: path.unwrap_or_default(),
            status,
            cause,
        });
    }
    pub fn route(
        &mut self,
        n: Node<'_>,
        method: Option<String>,
        raw: Option<&str>,
        handler: &str,
        mounted: bool,
    ) {
        let path = raw.map(paths::route_path);
        let (status, cause) = status(&method, &path, mounted);
        self.out.0.push(Route {
            at: self.at(n),
            method: method.unwrap_or_default().to_ascii_uppercase(),
            path: path.unwrap_or_default(),
            handler: handler.into(),
            status,
            cause,
        });
    }
}

fn status(
    method: &Option<String>,
    path: &Option<String>,
    mounted: bool,
) -> (&'static str, &'static str) {
    if mounted {
        ("unknown", "UnresolvedMount")
    } else if method.as_deref().is_none_or(str::is_empty) {
        ("unknown", "DynamicMethod")
    } else if path.is_none() {
        ("unknown", "DynamicPath")
    } else {
        ("static", "")
    }
}
