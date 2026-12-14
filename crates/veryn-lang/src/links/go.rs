use super::wave1::*;
use std::collections::BTreeSet;

fn selector(call: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let sel = field(call, "function")?;
    Some((field(sel, "operand")?, field(sel, "field")?))
}

fn mux(file: &File<'_>, value: Node<'_>) -> bool {
    let sel = field(value, "function").unwrap_or(value);
    field(sel, "operand").is_some_and(|id| file.is(id, "http", "http"))
        && field(sel, "field").is_some_and(|m| {
            matches!(
                (file.raw(m), value.kind()),
                ("DefaultServeMux", "selector_expression") | ("NewServeMux", "call_expression")
            )
        })
}

fn strip_prefix(file: &File<'_>, n: Node<'_>) -> bool {
    selector(n).is_some_and(|(pkg, m)| file.is(pkg, "http", "http") && file.raw(m) == "StripPrefix")
}

// Follow only wrapper arguments, not arbitrary expressions inside a server
// declaration. A prefix anywhere in the handler prevents the root exemption.
fn root_handler(file: &File<'_>, id: Node<'_>) -> bool {
    let mut value = id;
    for parent in ancestors(id) {
        match parent.kind() {
            "parenthesized_expression" | "literal_element" => value = parent,
            "argument_list" => {
                let Some(call) = parent.parent().filter(|p| p.kind() == "call_expression") else {
                    return false;
                };
                if let Some((pkg, name)) = selector(call)
                    && file.is(pkg, "http", "http")
                {
                    let handler = match file.raw(name) {
                        "ListenAndServe" => 1,
                        "ListenAndServeTLS" => 3,
                        "StripPrefix" => return false,
                        _ => continue,
                    };
                    return arguments(call).get(handler) == Some(&value)
                        && !walk(value).any(|n| strip_prefix(file, n));
                }
            }
            "call_expression" => value = parent,
            "keyed_element" => {
                let ty = parent
                    .parent()
                    .and_then(|body| body.parent())
                    .and_then(|literal| field(literal, "type"));
                return file.name(parent, "key") == "Handler"
                    && field(parent, "value") == Some(value)
                    && ty.is_some_and(|t| {
                        file.name(t, "name") == "Server"
                            && field(t, "package").is_some_and(|pkg| file.is(pkg, "http", "http"))
                    })
                    && !walk(value).any(|n| strip_prefix(file, n));
            }
            _ => return false,
        }
    }
    false
}

fn escapes(file: &File<'_>, id: Node<'_>, binding: usize) -> bool {
    if let Some(parent) = id.parent() {
        if parent.kind() == "expression_list"
            && parent
                .parent()
                .is_some_and(|decl| decl.id() == binding && field(decl, "left") == Some(parent))
        {
            return false;
        }
        if parent.kind() == "selector_expression"
            && field(parent, "operand") == Some(id)
            && matches!(file.name(parent, "field"), "Handle" | "HandleFunc")
            && parent
                .parent()
                .is_some_and(|call| field(call, "function") == Some(parent))
        {
            return false;
        }
    }
    !root_handler(file, id)
}

pub(super) fn collect(mut file: File<'_>) -> Output {
    let mut mounted = BTreeSet::new();
    let mut routes = Vec::new();
    for n in walk(file.root) {
        match n.kind() {
            "identifier" => {
                if let Some((binding, "mux")) = file.lookup(n)
                    && escapes(&file, n, binding)
                {
                    mounted.insert(binding);
                }
            }
            "import_spec" => {
                if field(n, "path").and_then(|p| file.literal(p)).as_deref() == Some("net/http")
                    && field(n, "name").is_none()
                {
                    file.bind(n, "http", "http");
                }
            }
            "parameter_declaration" | "variadic_parameter_declaration" => {
                for id in children(n)
                    .into_iter()
                    .filter(|id| id.kind() == "identifier")
                {
                    file.bind(n, file.raw(id), "");
                }
            }
            "short_var_declaration" | "assignment_statement" | "var_spec" => {
                let ids = field(n, "left").map(children).unwrap_or_else(|| {
                    children(n)
                        .into_iter()
                        .filter(|id| id.kind() == "identifier")
                        .collect()
                });
                let values = field(n, "right")
                    .or_else(|| field(n, "value"))
                    .map(children)
                    .unwrap_or_default();
                for (i, id) in ids.into_iter().enumerate() {
                    let kind = if n.kind() == "short_var_declaration"
                        && values.get(i).is_some_and(|&v| mux(&file, v))
                    {
                        "mux"
                    } else {
                        ""
                    };
                    file.bind(n, file.raw(id), kind);
                }
            }
            "call_expression" => {
                let Some((id, name)) = selector(n) else {
                    continue;
                };
                let Some((binding, kind)) = file.lookup(id) else {
                    continue;
                };
                if !matches!(kind, "http" | "mux") {
                    continue;
                }
                let method = file.raw(name);
                let args = arguments(n);
                let Some(&first) = args.first() else { continue };
                if matches!(method, "Handle" | "StripPrefix")
                    && let Some(&handler) = args.get(1)
                {
                    // Middleware may wrap more than one mux. Visit every binding.
                    let mut mount = false;
                    for part in walk(handler) {
                        if part.kind() == "identifier"
                            && let Some((target, "mux")) = file.lookup(part)
                        {
                            mounted.insert(target);
                            mount = true;
                        }
                        if strip_prefix(&file, part) {
                            mount = true;
                        }
                    }
                    if mount {
                        continue;
                    }
                }
                if matches!(method, "HandleFunc" | "Handle") {
                    let Some(&handler) = args.get(1) else {
                        continue;
                    };
                    routes.push((binding, n, first, handler));
                } else if kind == "http" {
                    let (verb, url) = match method {
                        "Get" | "Head" => (Some(method.to_ascii_uppercase()), first),
                        "Post" | "PostForm" => (Some("POST".into()), first),
                        "NewRequest" | "NewRequestWithContext" => {
                            let i = usize::from(method == "NewRequestWithContext");
                            let Some(&url) = args.get(i + 1) else {
                                continue;
                            };
                            let m = args[i];
                            let verb = file.literal(m).or_else(|| {
                                if !file.is(field(m, "operand")?, "http", "http") {
                                    return None;
                                }
                                Some(
                                    file.raw(field(m, "field")?)
                                        .strip_prefix("Method")?
                                        .to_owned(),
                                )
                            });
                            (verb, url)
                        }
                        _ => continue,
                    };
                    file.client(n, verb, url);
                }
            }
            _ => {}
        }
    }
    // A registration can precede the call that mounts its mux.
    for (binding, n, first, handler) in routes {
        let pattern = file.literal(first);
        let (method, path) = match pattern.as_deref() {
            Some(p) => match p.split_once([' ', '\t']) {
                Some((m, path)) => (Some(m.to_owned()), Some(path.trim_start())),
                None => (Some("ANY".into()), Some(p)),
            },
            None => (None, None),
        };
        let path = path.map(|p| p.replace("...}", "}"));
        file.route(
            n,
            method,
            path.as_deref(),
            file.identifier(handler),
            mounted.contains(&binding),
        );
    }
    file.out
}
