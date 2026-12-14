use super::bindings::{Binding, Bindings};
use super::{Client, Grammar, Route, paths};
use tree_sitter::Node;

pub(super) fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

pub(super) fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .collect()
}

pub(super) fn field<'a>(node: Node<'a>, name: &str) -> Option<Node<'a>> {
    node.child_by_field_name(name)
}

fn location(file: &str, node: Node<'_>) -> String {
    let p = node.start_position();
    format!("{file}:{}:{}", p.row + 1, p.column + 1)
}

fn method(node: Node<'_>, source: &str) -> Option<String> {
    paths::literal(node, source)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase())
}

fn fetch_method(options: Option<&Node<'_>>, source: &str) -> Option<String> {
    let Some(&options) = options else {
        return Some("GET".into());
    };
    if options.kind() != "object" {
        return None;
    }
    let mut result = Some("GET".into());
    for item in children(options) {
        if let Some(key) = field(item, "key") {
            if key.kind() == "computed_property_name" {
                result = None;
            } else if text(key, source) == "method"
                || paths::literal(key, source).as_deref() == Some("method")
            {
                result = field(item, "value").and_then(|v| method(v, source));
            }
        } else if item.kind() != "shorthand_property_identifier" || text(item, source) == "method" {
            result = None;
        }
    }
    result
}

fn decorator_methods(args: &[Node<'_>], source: &str) -> Vec<Option<String>> {
    for &arg in args {
        if arg.kind() == "dictionary_splat" {
            return vec![None];
        }
        if field(arg, "name").is_some_and(|k| text(k, source) == "methods") {
            let Some(list) = field(arg, "value").filter(|n| n.kind() == "list") else {
                return vec![None];
            };
            let mut methods = Vec::new();
            for entry in children(list) {
                let value = method(entry, source);
                if !methods.contains(&value) {
                    methods.push(value);
                }
            }
            return methods;
        }
    }
    vec![Some("GET".into())]
}

fn status(
    method: &Option<String>,
    path: &Option<String>,
    mounted: bool,
) -> (&'static str, &'static str) {
    if mounted {
        ("unknown", "UnresolvedMount")
    } else if method.is_none() {
        ("unknown", "DynamicMethod")
    } else if path.is_none() {
        ("unknown", "DynamicPath")
    } else {
        ("static", "")
    }
}

fn push_client(out: &mut Vec<Client>, at: String, method: Option<String>, path: Option<String>) {
    let (status, cause) = status(&method, &path, false);
    out.push(Client {
        at,
        method: method.unwrap_or_default(),
        path: path.unwrap_or_default(),
        status,
        cause,
    });
}

pub(super) fn collect(
    root: Node<'_>,
    file: &str,
    source: &str,
    grammar: Grammar,
) -> (Vec<Route>, Vec<Client>) {
    let python = grammar == Grammar::Python;
    let mut bindings = Bindings::new(source, python);
    let mut stack = vec![root];
    let mut calls = Vec::new();
    while let Some(node) = stack.pop() {
        bindings.observe(node);
        if matches!(node.kind(), "call" | "call_expression") {
            calls.push(node);
        }
        stack.extend(children(node).into_iter().rev());
    }
    let mut routes = Vec::new();
    let mut clients = Vec::new();
    for call in calls {
        let (Some(f), Some(arguments)) = (field(call, "function"), field(call, "arguments")) else {
            continue;
        };
        let args = children(arguments);
        let Some(&first) = args.first() else { continue };
        if !python
            && f.kind() == "identifier"
            && text(f, source) == "fetch"
            && bindings.resolve(f).is_none()
        {
            push_client(
                &mut clients,
                location(file, call),
                fetch_method(args.get(1), source),
                paths::client(first, source),
            );
            continue;
        }
        let (Some(obj), Some(prop)) = (
            field(f, "object"),
            field(f, if python { "attribute" } else { "property" }),
        ) else {
            continue;
        };
        if obj.kind() != "identifier" {
            continue;
        }
        let Some(binding) = bindings.resolve(obj) else {
            continue;
        };
        let name = text(prop, source);
        let verb = matches!(name, "get" | "post" | "put" | "patch" | "delete");
        if matches!(binding, Binding::Axios | Binding::Requests | Binding::Httpx) {
            if verb {
                push_client(
                    &mut clients,
                    location(file, call),
                    Some(name.to_ascii_uppercase()),
                    paths::client(first, source),
                );
            } else if binding == Binding::Requests
                && name == "request"
                && let Some(&url) = args.get(1)
            {
                push_client(
                    &mut clients,
                    location(file, call),
                    method(first, source),
                    paths::client(url, source),
                );
            }
            continue;
        }
        let mounted = binding == Binding::Mounted;
        let (site, handler, methods) = if python {
            let Some(decorator) = call.parent().filter(|p| p.kind() == "decorator") else {
                continue;
            };
            if !matches!(
                binding,
                Binding::FastApp | Binding::FlaskApp | Binding::Mounted
            ) {
                continue;
            }
            let methods = if verb {
                vec![Some(name.to_ascii_uppercase())]
            } else if (name == "api_route" && binding != Binding::FlaskApp)
                || (name == "route" && binding != Binding::FastApp)
            {
                decorator_methods(&args, source)
            } else {
                continue;
            };
            let handler = decorator
                .parent()
                .and_then(|p| field(p, "definition"))
                .and_then(|d| field(d, "name"));
            (decorator, handler, methods)
        } else {
            if !(mounted || binding == Binding::App) || !(verb || name == "all") || args.len() < 2 {
                continue;
            }
            let method = if name == "all" {
                "ANY".into()
            } else {
                name.to_ascii_uppercase()
            };
            (call, args.last().copied(), vec![Some(method)])
        };
        let path = paths::route(first, source);
        let handler = handler
            .filter(|h| h.kind() == "identifier")
            .map(|h| text(h, source))
            .unwrap_or("");
        for method in methods {
            let (status, cause) = status(&method, &path, mounted);
            routes.push(Route {
                at: location(file, site),
                handler: handler.into(),
                method: method.unwrap_or_default(),
                path: path.clone().unwrap_or_default(),
                status,
                cause,
            });
        }
    }
    (routes, clients)
}
