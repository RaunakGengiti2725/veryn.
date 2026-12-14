use super::wave1::*;

fn attribute_name(name: &str) -> &str {
    let simple = name.rsplit('.').next().unwrap_or(name);
    simple.strip_suffix("Attribute").unwrap_or(simple)
}

fn attributes(n: Node<'_>) -> impl Iterator<Item = (Node<'_>, Node<'_>)> {
    children(n)
        .into_iter()
        .filter(|l| l.kind() == "attribute_list")
        .flat_map(|l| {
            children(l)
                .into_iter()
                .filter(|a| a.kind() == "attribute")
                .map(move |a| (l, a))
        })
}

fn member(n: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let f = field(n, "function")?;
    Some((field(f, "expression")?, field(f, "name")?))
}

fn receiver(file: &File<'_>, mut n: Node<'_>) -> &'static str {
    let mut grouped = false;
    while let Some((obj, name)) = member(n) {
        match file.raw(name) {
            "MapGroup" => {
                grouped = true;
                n = obj;
            }
            "CreateBuilder" if file.raw(obj) == "WebApplication" && !grouped => return "builder",
            "Build"
                if file.lookup(obj).is_some_and(|(_, k)| k == "builder")
                    || member(obj).is_some_and(|(v, m)| {
                        file.raw(v) == "WebApplication" && file.raw(m) == "CreateBuilder"
                    }) =>
            {
                return if grouped { "group" } else { "app" };
            }
            _ => return "",
        }
    }
    match file.lookup(n) {
        Some((_, "app")) if grouped => "group",
        Some((_, kind)) => kind,
        _ => "",
    }
}

pub(super) fn collect(mut file: File<'_>) -> Output {
    let (mut builder, mut mvc, mut http) = (false, false, false);
    for n in walk(file.root) {
        match n.kind() {
            "using_directive" => match file
                .raw(n)
                .split_whitespace()
                .collect::<Vec<_>>()
                .as_slice()
            {
                ["using", "Microsoft.AspNetCore.Builder;"] => builder = true,
                ["using", "Microsoft.AspNetCore.Mvc;"] => mvc = true,
                ["using", "System.Net.Http;"] => http = true,
                _ => {}
            },
            "parameter" => {
                let kind = if builder && file.name(n, "type") == "WebApplication" {
                    "app"
                } else {
                    ""
                };
                file.bind(n, file.name(n, "name"), kind);
            }
            "variable_declarator" => {
                let Some(&v) = children(n).last() else {
                    continue;
                };
                let kind = if http
                    && v.kind() == "object_creation_expression"
                    && file.name(v, "type") == "HttpClient"
                {
                    "http"
                } else if builder && v.kind() == "invocation_expression" {
                    receiver(&file, v)
                } else {
                    ""
                };
                file.bind(n, file.name(n, "name"), kind);
            }
            "method_declaration" if mvc => {
                let Some(class) = ancestors(n).find(|p| p.kind() == "class_declaration") else {
                    continue;
                };
                let bases: Vec<_> = children(class)
                    .into_iter()
                    .filter(|b| b.kind() == "base_list")
                    .flat_map(children)
                    .map(|b| file.raw(b))
                    .collect();
                let framework_base = |b: &&str| matches!(*b, "ControllerBase" | "Controller");
                if !attributes(class)
                    .any(|(_, a)| attribute_name(file.name(a, "name")) == "ApiController")
                    && !bases.iter().any(framework_base)
                {
                    continue;
                }
                let mounted = bases.first().is_some_and(|base| !framework_base(base))
                    || attributes(class)
                        .any(|(_, a)| attribute_name(file.name(a, "name")) == "Route");
                for (list, a) in attributes(n) {
                    let Some(verb) = attribute_name(file.name(a, "name"))
                        .strip_prefix("Http")
                        .filter(|m| is_verb(&m.to_ascii_lowercase()))
                    else {
                        continue;
                    };
                    let path = children(a)
                        .into_iter()
                        .find(|v| v.kind() == "attribute_argument_list")
                        .and_then(|v| children(v).first().copied())
                        .and_then(|v| children(v).first().copied())
                        .and_then(|v| file.literal(v));
                    file.route(
                        list,
                        Some(verb.into()),
                        path.as_deref(),
                        file.name(n, "name"),
                        mounted,
                    );
                }
            }
            "invocation_expression" => {
                let Some((obj, name)) = member(n) else {
                    continue;
                };
                let args = arguments(n);
                let Some(&url) = args.first() else { continue };
                let method = file.raw(name);
                match receiver(&file, obj) {
                    kind @ ("app" | "group") if builder => {
                        let (methods, i) = if method == "MapMethods" {
                            let Some(&array) = args.get(1) else { continue };
                            let mut methods: Vec<_> = children(array)
                                .into_iter()
                                .filter(|c| c.kind() == "initializer_expression")
                                .flat_map(children)
                                .map(|s| file.literal(s))
                                .collect();
                            if methods.is_empty() {
                                methods.push(None)
                            }
                            (methods, 2)
                        } else if let Some(verb) = method
                            .strip_prefix("Map")
                            .filter(|v| is_verb(&v.to_ascii_lowercase()))
                        {
                            (vec![Some(verb.into())], 1)
                        } else {
                            continue;
                        };
                        let Some(&handler) = args.get(i) else {
                            continue;
                        };
                        for m in methods {
                            file.route(
                                n,
                                m,
                                file.literal(url).as_deref(),
                                file.identifier(handler),
                                kind == "group",
                            );
                        }
                    }
                    "http" if http => match method {
                        "GetAsync" | "GetStringAsync" | "GetByteArrayAsync" | "GetStreamAsync" => {
                            file.client(n, Some("GET".into()), url)
                        }
                        "PostAsync" | "PutAsync" | "PatchAsync" | "DeleteAsync" => {
                            file.client(n, Some(method.trim_end_matches("Async").into()), url)
                        }
                        "SendAsync"
                            if url.kind() == "object_creation_expression"
                                && file.name(url, "type") == "HttpRequestMessage" =>
                        {
                            if let [m, u, ..] = arguments(url).as_slice() {
                                let verb = file
                                    .raw(*m)
                                    .strip_prefix("HttpMethod.")
                                    .filter(|v| v.chars().all(|c| c.is_ascii_alphabetic()))
                                    .map(str::to_owned);
                                file.client(n, verb, *u);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }
    file.out
}
