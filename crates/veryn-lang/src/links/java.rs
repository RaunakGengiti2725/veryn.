use super::wave1::*;
use std::collections::BTreeSet;

fn annotations(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    children(n)
        .into_iter()
        .filter(|m| m.kind() == "modifiers")
        .flat_map(children)
        .filter(|a| matches!(a.kind(), "annotation" | "marker_annotation"))
}

fn web_factory(file: &File<'_>, mut n: Node<'_>) -> bool {
    if file.name(n, "name") == "create" {
        return file.name(n, "object") == "WebClient";
    }
    if file.name(n, "name") != "build" {
        return false;
    }
    while let Some(obj) = field(n, "object") {
        if file.raw(obj) == "WebClient" {
            return file.name(n, "name") == "builder";
        }
        n = obj;
    }
    false
}

pub(super) fn collect(mut file: File<'_>) -> Output {
    let mut imports = BTreeSet::new();
    for n in walk(file.root) {
        let spring = |name: &str| {
            imports.contains("org.springframework.web.bind.annotation.*")
                || imports
                    .contains(format!("org.springframework.web.bind.annotation.{name}").as_str())
        };
        match n.kind() {
            "import_declaration" => {
                if let Some(path) = file.raw(n).strip_prefix("import ") {
                    imports.insert(path.trim_end_matches(';').trim());
                }
            }
            "method_declaration" => {
                let Some(class) = ancestors(n).find(|p| p.kind() == "class_declaration") else {
                    continue;
                };
                let attrs: Vec<_> = annotations(class).map(|a| file.name(a, "name")).collect();
                if !(attrs.contains(&"RestController") && spring("RestController")
                    || attrs.contains(&"Controller")
                        && (spring("Controller")
                            || imports.contains("org.springframework.stereotype.Controller")))
                {
                    continue;
                }
                // Spring can inherit mappings from either a base class or an interface.
                let inherited =
                    field(class, "superclass").is_some() || field(class, "interfaces").is_some();
                let mounted = inherited
                    || attrs
                        .iter()
                        .any(|name| name.rsplit('.').next() == Some("RequestMapping"));
                for a in annotations(n) {
                    let name = file.name(a, "name");
                    if !spring(name) {
                        continue;
                    }
                    let mut method = match name {
                        "GetMapping" | "PostMapping" | "PutMapping" | "PatchMapping"
                        | "DeleteMapping" => Some(name.trim_end_matches("Mapping").to_owned()),
                        "RequestMapping" => Some("ANY".into()),
                        _ => continue,
                    };
                    let mut path = None;
                    for arg in arguments(a) {
                        match file.name(arg, "key") {
                            "" => path = file.literal(arg),
                            "path" | "value" => {
                                path = field(arg, "value").and_then(|v| file.literal(v))
                            }
                            "method" => {
                                method = file
                                    .name(arg, "value")
                                    .strip_prefix("RequestMethod.")
                                    .map(str::to_owned)
                            }
                            _ => {}
                        }
                    }
                    file.route(a, method, path.as_deref(), file.name(n, "name"), mounted);
                }
            }
            "formal_parameter" | "variable_declarator" => {
                let Some(parent) = n.parent() else { continue };
                let ty = file.name(
                    if n.kind() == "formal_parameter" {
                        n
                    } else {
                        parent
                    },
                    "type",
                );
                let init = field(n, "value");
                let kind = if imports.contains("org.springframework.web.client.RestTemplate")
                    && (ty == "RestTemplate"
                        || init.is_some_and(|v| {
                            v.kind() == "object_creation_expression"
                                && file.name(v, "type") == "RestTemplate"
                        })) {
                    "rest"
                } else if imports
                    .contains("org.springframework.web.reactive.function.client.WebClient")
                    && (ty == "WebClient" || init.is_some_and(|v| web_factory(&file, v)))
                {
                    "web"
                } else {
                    ""
                };
                file.bind(n, file.name(n, "name"), kind);
            }
            "method_invocation" => {
                let Some(obj) = field(n, "object") else {
                    continue;
                };
                let args = arguments(n);
                let Some(&url) = args.first() else { continue };
                let constant = |v: Node<'_>| {
                    file.raw(v)
                        .strip_prefix("HttpMethod.")
                        .filter(|s| s.chars().all(|c| c.is_ascii_uppercase()))
                        .map(str::to_owned)
                };
                let method = if file.lookup(obj).is_some_and(|(_, k)| k == "rest") {
                    match file.name(n, "name") {
                        "getForObject" | "getForEntity" => Some("GET".into()),
                        "postForObject" | "postForEntity" | "postForLocation" => {
                            Some("POST".into())
                        }
                        "put" | "delete" => Some(file.name(n, "name").into()),
                        "exchange" => args.get(1).copied().and_then(constant),
                        _ => continue,
                    }
                } else if file.name(n, "name") == "uri"
                    && field(obj, "object")
                        .and_then(|id| file.lookup(id))
                        .is_some_and(|(_, k)| k == "web")
                {
                    match file.name(obj, "name") {
                        "method" => arguments(obj).first().copied().and_then(constant),
                        verb if is_verb(verb) => Some(verb.into()),
                        _ => continue,
                    }
                } else {
                    continue;
                };
                file.client(n, method, url);
            }
            _ => {}
        }
    }
    file.out
}
