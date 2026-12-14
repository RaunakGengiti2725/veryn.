use super::wave1::*;

fn mounted(file: &File<'_>, n: Node<'_>) -> bool {
    ancestors(n).any(|p| {
        matches!(
            p.kind(),
            "scoped_call_expression" | "member_call_expression"
        ) && file.name(p, "name") == "group"
    })
}

fn array(n: Node<'_>) -> Vec<Node<'_>> {
    if n.kind() != "array_creation_expression" {
        return Vec::new();
    }
    children(n)
        .into_iter()
        .filter_map(|e| children(e).last().copied())
        .collect()
}

pub(super) fn collect(mut file: File<'_>) -> Output {
    let (mut route, mut guzzle) = (false, false);
    for n in walk(file.root) {
        match n.kind() {
            "namespace_definition" => {
                route = false;
                guzzle = false;
            }
            "namespace_use_declaration" => match file
                .raw(n)
                .trim_end_matches(';')
                .split_whitespace()
                .collect::<Vec<_>>()
                .as_slice()
            {
                ["use", "Illuminate\\Support\\Facades\\Route"] => route = true,
                ["use", "GuzzleHttp\\Client"] => guzzle = true,
                _ => {}
            },
            "assignment_expression" => {
                let kind = if guzzle
                    && field(n, "right").is_some_and(|v| {
                        v.kind() == "object_creation_expression"
                            && children(v)
                                .first()
                                .is_some_and(|&c| file.raw(c) == "Client")
                    }) {
                    "guzzle"
                } else {
                    ""
                };
                file.bind(n, file.name(n, "left"), kind);
            }
            "simple_parameter" => file.bind(n, file.name(n, "name"), ""),
            "scoped_call_expression" if route && file.name(n, "scope") == "Route" => {
                let args = arguments(n);
                let verb = file.name(n, "name");
                let Some(&first) = args.first() else { continue };
                let (methods, i) = if verb == "match" {
                    let mut methods: Vec<_> =
                        array(first).into_iter().map(|m| file.literal(m)).collect();
                    if methods.is_empty() {
                        methods.push(None)
                    }
                    (methods, 1)
                } else if is_verb(verb) || verb == "any" {
                    (vec![Some(verb.into())], 0)
                } else {
                    continue;
                };
                let Some(&url) = args.get(i) else { continue };
                let handler = args
                    .get(i + 1)
                    .and_then(|&arg| {
                        let pair = array(arg);
                        if pair.len() == 2 && file.raw(pair[0]).ends_with("::class") {
                            file.literal(pair[1])
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                for method in methods {
                    file.route(
                        n,
                        method,
                        file.literal(url).as_deref(),
                        &handler,
                        mounted(&file, n),
                    );
                }
            }
            "member_call_expression"
                if field(n, "object")
                    .and_then(|id| file.lookup(id))
                    .is_some_and(|(_, k)| k == "guzzle") =>
            {
                let args = arguments(n);
                match (file.name(n, "name"), args.as_slice()) {
                    ("request", [m, url, ..]) => file.client(n, file.literal(*m), *url),
                    (verb, [url, ..]) if is_verb(verb) => file.client(n, Some(verb.into()), *url),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    file.out
}
