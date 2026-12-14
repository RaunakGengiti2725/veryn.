use super::extract::{children, text};
use tree_sitter::Node;

// Keep substitutions distinct from literal braces until segment boundaries
// are known. No expression, including one in a query, is evaluated.
fn string(node: Node<'_>, source: &str) -> Option<String> {
    if !matches!(node.kind(), "string" | "template_string") {
        return None;
    }
    let raw = text(node, source);
    let prefix = raw.find(['\'', '"', '`'])?;
    if !matches!(
        raw[..prefix].to_ascii_lowercase().as_str(),
        "" | "f" | "r" | "fr" | "rf" | "u"
    ) {
        return None;
    }
    let width = if raw[prefix..].starts_with("\"\"\"") || raw[prefix..].starts_with("'''") {
        3
    } else {
        1
    };
    let mut start = node.start_byte() + prefix + width;
    let mut value = String::new();
    if raw.contains(['\\', '\0']) {
        return None;
    }
    for child in children(node) {
        if matches!(child.kind(), "template_substitution" | "interpolation") {
            value.push_str(source.get(start..child.start_byte())?);
            value.push('\0');
            start = child.end_byte();
        }
    }
    value.push_str(source.get(start..node.end_byte() - width)?);
    Some(value)
}

pub(super) fn literal(node: Node<'_>, source: &str) -> Option<String> {
    string(node, source).filter(|v| !v.contains('\0'))
}

pub(super) fn client(node: Node<'_>, source: &str) -> Option<String> {
    client_path(&string(node, source)?)
}

pub(super) fn client_path(raw: &str) -> Option<String> {
    let url = raw.split('?').next()?;
    let path = if let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .or_else(|| url.strip_prefix("//"))
    {
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if host.is_empty() || host.contains('\0') {
            return None;
        }
        if path.is_empty() { "/" } else { path }
    } else {
        url
    };
    if !path.starts_with('/') {
        return None;
    }
    if path.split('/').any(|s| s.contains('\0') && s != "\0") {
        return None;
    }
    Some(path.replace('\0', "{}"))
}

pub(super) fn route(node: Node<'_>, source: &str) -> Option<String> {
    Some(route_path(&literal(node, source)?))
}

pub(super) fn route_path(raw: &str) -> String {
    raw.split('/')
        .map(|part| {
            let param = part
                .strip_prefix(':')
                .or_else(|| part.strip_prefix('{')?.strip_suffix('}'))
                .or_else(|| part.strip_prefix('<')?.strip_suffix('>'));
            if param.is_some_and(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
            }) {
                "{}"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}
