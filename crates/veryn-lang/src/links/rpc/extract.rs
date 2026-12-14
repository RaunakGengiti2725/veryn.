use super::{Consumer, FileFindings, Producer, Registration, RpcClient, ServerCandidate};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(super) fn at(file: &str, node: Node<'_>) -> String {
    let p = node.start_position();
    format!("{file}:{}:{}", p.row + 1, p.column + 1)
}

pub(super) fn text<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    &src[node.byte_range()]
}

pub(super) fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub(super) fn snake_to_pascal(s: &str) -> String {
    s.split('_')
        .filter(|part| !part.is_empty())
        .map(capitalize_first)
        .collect()
}

pub(super) fn unquote_simple(raw: &str) -> Option<String> {
    let s = raw.trim();
    if let Some(inner) = s
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
    {
        return Some(inner.to_string());
    }
    if let Some(inner) = s.strip_prefix("@\"").and_then(|v| v.strip_suffix('"')) {
        return Some(inner.to_string());
    }
    if let Some(rest) = s
        .strip_prefix('r')
        .or_else(|| s.strip_prefix('R'))
        .or_else(|| s.strip_prefix('b'))
        .or_else(|| s.strip_prefix('u'))
        && let Some(inner) = rest
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| rest.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
    {
        return Some(inner.to_string());
    }
    None
}

pub(super) fn walk(node: Node<'_>, f: &mut impl FnMut(Node<'_>)) {
    f(node);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, f);
    }
}

pub(super) fn named_children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn js_static_string(node: Node<'_>, src: &str) -> Option<String> {
    match node.kind() {
        "string" => unquote_simple(text(node, src)),
        "template_string" => {
            if named_children(node)
                .iter()
                .any(|c| c.kind() == "template_substitution")
            {
                return None;
            }
            let raw = text(node, src);
            raw.strip_prefix('`')
                .and_then(|v| v.strip_suffix('`'))
                .map(str::to_string)
        }
        _ => None,
    }
}

fn js_is_regex(node: Node<'_>) -> bool {
    node.kind() == "regex"
}

pub(super) fn collect_js(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut grpc_services: BTreeMap<String, String> = BTreeMap::new();
    let mut grpc_clients: BTreeMap<String, String> = BTreeMap::new();
    let mut grpc_server_ctors: BTreeSet<String> = BTreeSet::new();
    let mut kafka_ctors: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| {
        if node.kind() != "import_statement" {
            return;
        }
        let Some(source_node) = node.child_by_field_name("source") else {
            return;
        };
        let Some(module_path) = js_static_string(source_node, src) else {
            return;
        };
        let mut names = Vec::new();
        walk(node, &mut |n| {
            if n.kind() == "import_specifier"
                && let Some(orig) = n.child_by_field_name("name")
            {
                let local = n
                    .child_by_field_name("alias")
                    .map_or_else(|| text(orig, src), |a| text(a, src));
                names.push((text(orig, src).to_string(), local.to_string()));
            }
        });
        if module_path.ends_with("_grpc_pb") {
            for (orig, local) in names {
                if let Some(svc) = orig.strip_suffix("Service")
                    && !svc.is_empty()
                {
                    grpc_services.insert(local, svc.to_string());
                } else if let Some(svc) = orig.strip_suffix("Client")
                    && !svc.is_empty()
                {
                    grpc_clients.insert(local, svc.to_string());
                }
            }
        } else if module_path == "@grpc/grpc-js" {
            for (orig, local) in names {
                if orig == "Server" {
                    grpc_server_ctors.insert(local);
                }
            }
        } else if module_path == "kafkajs" {
            for (orig, local) in names {
                if orig == "Kafka" {
                    kafka_ctors.insert(local);
                }
            }
        }
    });

    let mut grpc_servers: BTreeSet<String> = BTreeSet::new();
    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut kafka_instances: BTreeSet<String> = BTreeSet::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    // Pass 1: bindings
    walk(root, &mut |node| {
        let (lhs, rhs) = match node.kind() {
            "variable_declarator" => (
                node.child_by_field_name("name"),
                node.child_by_field_name("value"),
            ),
            "assignment_expression" => (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ),
            _ => return,
        };
        let (Some(lhs), Some(rhs)) = (lhs, rhs) else {
            return;
        };
        if lhs.kind() != "identifier" {
            return;
        }
        let var = text(lhs, src).to_string();
        match rhs.kind() {
            "new_expression" => {
                if let Some(ctor) = rhs.child_by_field_name("constructor") {
                    let cname = text(ctor, src);
                    if grpc_server_ctors.contains(cname) {
                        grpc_servers.insert(var);
                    } else if let Some(svc) = grpc_clients.get(cname) {
                        stubs.insert(var, svc.clone());
                    } else if kafka_ctors.contains(cname) {
                        kafka_instances.insert(var);
                    }
                }
            }
            "call_expression" => {
                if let Some(func) = rhs.child_by_field_name("function")
                    && func.kind() == "member_expression"
                    && let (Some(obj), Some(prop)) = (
                        func.child_by_field_name("object"),
                        func.child_by_field_name("property"),
                    )
                    && kafka_instances.contains(text(obj, src))
                {
                    match text(prop, src) {
                        "producer" => {
                            producers.insert(var);
                        }
                        "consumer" => {
                            consumers.insert(var);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    });

    // Pass 2: calls
    walk(root, &mut |node| {
        if node.kind() != "call_expression" {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let args = node
            .child_by_field_name("arguments")
            .map(named_children)
            .unwrap_or_default();

        if func.kind() == "member_expression"
            && let (Some(obj), Some(prop)) = (
                func.child_by_field_name("object"),
                func.child_by_field_name("property"),
            )
        {
            let obj_name = text(obj, src);
            let prop_name = text(prop, src);

            if grpc_servers.contains(obj_name) && prop_name == "addService" && args.len() >= 2 {
                if let Some(svc) = grpc_services.get(text(args[0], src))
                    && args[1].kind() == "object"
                {
                    for entry in named_children(args[1]) {
                        let key_node = match entry.kind() {
                            "pair" => entry.child_by_field_name("key"),
                            "shorthand_property_identifier" => Some(entry),
                            "method_definition" => entry.child_by_field_name("name"),
                            _ => None,
                        };
                        if let Some(key) = key_node {
                            let raw_key = text(key, src);
                            let method =
                                unquote_simple(raw_key).unwrap_or_else(|| raw_key.to_string());
                            out.server_candidates.push(ServerCandidate {
                                class_or_type: String::new(),
                                service: svc.clone(),
                                method: capitalize_first(&method),
                                at: at(file, key),
                                registered_in_file: true,
                            });
                        }
                    }
                }
                return;
            }

            if let Some(svc) = stubs.get(obj_name) {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: capitalize_first(prop_name),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
                return;
            }

            if producers.contains(obj_name) && prop_name == "send" {
                if let Some(arg0) = args.first()
                    && arg0.kind() == "object"
                    && let Some(topic_val) = js_object_prop(*arg0, "topic", src)
                {
                    if let Some(t) = js_static_string(topic_val, src) {
                        out.producer.push(Producer {
                            topic: t,
                            at: at(file, node),
                            status: "static",
                            cause: "",
                        });
                    } else {
                        out.producer.push(Producer {
                            topic: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicTopic",
                        });
                    }
                }
                return;
            }

            if consumers.contains(obj_name)
                && prop_name == "subscribe"
                && let Some(arg0) = args.first()
                && arg0.kind() == "object"
            {
                if let Some(topic_val) = js_object_prop(*arg0, "topic", src) {
                    push_js_consumer_expr(topic_val, node, file, src, &mut out.consumer);
                } else if let Some(topics_val) = js_object_prop(*arg0, "topics", src) {
                    if topics_val.kind() == "array" {
                        for elem in named_children(topics_val) {
                            push_js_consumer_expr(elem, node, file, src, &mut out.consumer);
                        }
                    } else {
                        out.consumer.push(Consumer {
                            topic: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicTopic",
                        });
                    }
                }
            }
        } else if func.kind() == "subscript_expression"
            && let (Some(obj), Some(index)) = (
                func.child_by_field_name("object"),
                func.child_by_field_name("index"),
            )
            && let Some(svc) = stubs.get(text(obj, src))
        {
            if let Some(m) = js_static_string(index, src) {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: capitalize_first(&m),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
            } else {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: String::new(),
                    at: at(file, node),
                    status: "unknown",
                    cause: "DynamicMethod",
                });
            }
        }
    });

    out
}

fn js_object_prop<'a>(obj: Node<'a>, key: &str, src: &str) -> Option<Node<'a>> {
    for entry in named_children(obj) {
        match entry.kind() {
            "pair" => {
                if let (Some(k), Some(v)) = (
                    entry.child_by_field_name("key"),
                    entry.child_by_field_name("value"),
                ) && text(k, src) == key
                {
                    return Some(v);
                }
            }
            "shorthand_property_identifier" if text(entry, src) == key => {
                return Some(entry);
            }
            _ => {}
        }
    }
    None
}

fn push_js_consumer_expr(
    expr: Node<'_>,
    call_node: Node<'_>,
    file: &str,
    src: &str,
    out: &mut Vec<Consumer>,
) {
    if js_is_regex(expr) {
        out.push(Consumer {
            topic: String::new(),
            at: at(file, call_node),
            status: "unknown",
            cause: "PatternTopic",
        });
    } else if let Some(t) = js_static_string(expr, src) {
        out.push(Consumer {
            topic: t,
            at: at(file, call_node),
            status: "static",
            cause: "",
        });
    } else {
        out.push(Consumer {
            topic: String::new(),
            at: at(file, call_node),
            status: "unknown",
            cause: "DynamicTopic",
        });
    }
}

fn py_static_string(node: Node<'_>, src: &str) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    if named_children(node)
        .iter()
        .any(|c| c.kind() == "interpolation")
    {
        return None;
    }
    unquote_simple(text(node, src))
}

pub(super) fn collect_python(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut pb_modules: BTreeSet<String> = BTreeSet::new();
    let mut direct_servicers: BTreeMap<String, String> = BTreeMap::new();
    let mut direct_stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut direct_adders: BTreeMap<String, String> = BTreeMap::new();
    let mut kafka_producer_ctors: BTreeSet<String> = BTreeSet::new();
    let mut kafka_consumer_ctors: BTreeSet<String> = BTreeSet::new();
    let mut kafka_modules: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| match node.kind() {
        "import_statement" => {
            for child in named_children(node) {
                let (mod_name, alias) = match child.kind() {
                    "dotted_name" => {
                        let m = text(child, src);
                        (m, m)
                    }
                    "aliased_import" => {
                        let Some(n) = child.child_by_field_name("name") else {
                            continue;
                        };
                        let a = child
                            .child_by_field_name("alias")
                            .map_or_else(|| text(n, src), |x| text(x, src));
                        (text(n, src), a)
                    }
                    _ => continue,
                };
                if mod_name.ends_with("_pb2_grpc") {
                    pb_modules.insert(alias.to_string());
                } else if mod_name == "kafka" {
                    kafka_modules.insert(alias.to_string());
                }
            }
        }
        "import_from_statement" => {
            let Some(mod_node) = node.child_by_field_name("module_name") else {
                return;
            };
            let mod_name = text(mod_node, src);
            let mut cursor = node.walk();
            for child in node.children_by_field_name("name", &mut cursor) {
                let (orig, local) = match child.kind() {
                    "dotted_name" | "identifier" => {
                        let t = text(child, src);
                        (t, t)
                    }
                    "aliased_import" => {
                        let Some(n) = child.child_by_field_name("name") else {
                            continue;
                        };
                        let a = child
                            .child_by_field_name("alias")
                            .map_or_else(|| text(n, src), |x| text(x, src));
                        (text(n, src), a)
                    }
                    _ => continue,
                };
                if mod_name.ends_with("_pb2_grpc") {
                    if let Some(svc) = orig.strip_suffix("Servicer")
                        && !svc.is_empty()
                    {
                        direct_servicers.insert(local.to_string(), svc.to_string());
                    } else if let Some(svc) = orig.strip_suffix("Stub")
                        && !svc.is_empty()
                    {
                        direct_stubs.insert(local.to_string(), svc.to_string());
                    } else if let Some(svc) = orig
                        .strip_prefix("add_")
                        .and_then(|s| s.strip_suffix("Servicer_to_server"))
                        && !svc.is_empty()
                    {
                        direct_adders.insert(local.to_string(), svc.to_string());
                    }
                } else if mod_name == "kafka" || mod_name.starts_with("kafka.") {
                    if orig == "KafkaProducer" {
                        kafka_producer_ctors.insert(local.to_string());
                    } else if orig == "KafkaConsumer" {
                        kafka_consumer_ctors.insert(local.to_string());
                    }
                }
            }
        }
        _ => {}
    });

    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    // Classes & variable bindings
    walk(root, &mut |node| match node.kind() {
        "class_definition" => {
            let Some(name_node) = node.child_by_field_name("name") else {
                return;
            };
            let class_name = text(name_node, src);
            let Some(supers) = node.child_by_field_name("superclasses") else {
                return;
            };
            let mut matched_service = None;
            for base in named_children(supers) {
                if base.kind() == "attribute"
                    && let (Some(obj), Some(attr)) = (
                        base.child_by_field_name("object"),
                        base.child_by_field_name("attribute"),
                    )
                    && pb_modules.contains(text(obj, src))
                    && let Some(svc) = text(attr, src).strip_suffix("Servicer")
                    && !svc.is_empty()
                {
                    matched_service = Some(svc.to_string());
                } else if let Some(svc) = direct_servicers.get(text(base, src)) {
                    matched_service = Some(svc.clone());
                }
            }
            let Some(svc) = matched_service else {
                return;
            };
            if let Some(body) = node.child_by_field_name("body") {
                for stmt in named_children(body) {
                    let fn_node = if stmt.kind() == "function_definition" {
                        Some(stmt)
                    } else if stmt.kind() == "decorated_definition" {
                        stmt.child_by_field_name("definition")
                            .filter(|d| d.kind() == "function_definition")
                    } else {
                        None
                    };
                    if let Some(f) = fn_node
                        && let Some(mname) = f.child_by_field_name("name")
                    {
                        let m = text(mname, src);
                        if !m.starts_with("__") {
                            out.server_candidates.push(ServerCandidate {
                                class_or_type: class_name.to_string(),
                                service: svc.clone(),
                                method: m.to_string(),
                                at: at(file, f),
                                registered_in_file: false,
                            });
                        }
                    }
                }
            }
        }
        "assignment" => {
            let (Some(lhs), Some(rhs)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) else {
                return;
            };
            if lhs.kind() != "identifier" || rhs.kind() != "call" {
                return;
            }
            let var = text(lhs, src).to_string();
            let Some(func) = rhs.child_by_field_name("function") else {
                return;
            };
            if let Some(svc) = py_stub_service(func, src, &pb_modules, &direct_stubs) {
                stubs.insert(var, svc);
            } else if py_is_ctor(
                func,
                src,
                &kafka_modules,
                &kafka_producer_ctors,
                "KafkaProducer",
            ) {
                producers.insert(var);
            } else if py_is_ctor(
                func,
                src,
                &kafka_modules,
                &kafka_consumer_ctors,
                "KafkaConsumer",
            ) {
                consumers.insert(var);
            }
        }
        _ => {}
    });

    // Calls
    walk(root, &mut |node| {
        if node.kind() != "call" {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let args = node
            .child_by_field_name("arguments")
            .map(named_children)
            .unwrap_or_default();

        // Registration: pb.add_DocServiceServicer_to_server(DocServicer(), server)
        if let Some(svc) = py_adder_service(func, src, &pb_modules, &direct_adders) {
            if let Some(arg0) = args.first() {
                let cname = if arg0.kind() == "call" {
                    arg0.child_by_field_name("function")
                        .map(|f| text(f, src).to_string())
                } else {
                    Some(text(*arg0, src).to_string())
                };
                if let Some(class_or_type) = cname {
                    out.registrations.push(Registration {
                        class_or_type,
                        service: Some(svc),
                    });
                }
            }
            return;
        }

        // Dynamic method: getattr(stub, name)(req)
        if func.kind() == "call"
            && let Some(inner_fn) = func.child_by_field_name("function")
            && text(inner_fn, src) == "getattr"
            && let Some(inner_args) = func.child_by_field_name("arguments").map(named_children)
            && inner_args.len() >= 2
            && let Some(svc) = stubs.get(text(inner_args[0], src))
        {
            if let Some(m) = py_static_string(inner_args[1], src) {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: m,
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
            } else {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: String::new(),
                    at: at(file, node),
                    status: "unknown",
                    cause: "DynamicMethod",
                });
            }
            return;
        }

        // KafkaConsumer("doc.created", ...)
        if py_is_ctor(
            func,
            src,
            &kafka_modules,
            &kafka_consumer_ctors,
            "KafkaConsumer",
        ) {
            for arg in &args {
                if arg.kind() == "keyword_argument" {
                    continue;
                }
                if let Some(t) = py_static_string(*arg, src) {
                    out.consumer.push(Consumer {
                        topic: t,
                        at: at(file, node),
                        status: "static",
                        cause: "",
                    });
                } else {
                    out.consumer.push(Consumer {
                        topic: String::new(),
                        at: at(file, node),
                        status: "unknown",
                        cause: "DynamicTopic",
                    });
                }
            }
            return;
        }

        if func.kind() == "attribute"
            && let (Some(obj), Some(attr)) = (
                func.child_by_field_name("object"),
                func.child_by_field_name("attribute"),
            )
        {
            let obj_name = text(obj, src);
            let attr_name = text(attr, src);

            if let Some(svc) = stubs.get(obj_name) {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: attr_name.to_string(),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
                return;
            }

            if producers.contains(obj_name) && attr_name == "send" {
                let topic_arg = py_kwarg(&args, "topic", src).or_else(|| {
                    args.iter()
                        .copied()
                        .find(|a| a.kind() != "keyword_argument")
                });
                if let Some(arg) = topic_arg {
                    if let Some(t) = py_static_string(arg, src) {
                        out.producer.push(Producer {
                            topic: t,
                            at: at(file, node),
                            status: "static",
                            cause: "",
                        });
                    } else {
                        out.producer.push(Producer {
                            topic: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicTopic",
                        });
                    }
                }
                return;
            }

            if consumers.contains(obj_name) && attr_name == "subscribe" {
                if py_kwarg(&args, "pattern", src).is_some() {
                    out.consumer.push(Consumer {
                        topic: String::new(),
                        at: at(file, node),
                        status: "unknown",
                        cause: "PatternTopic",
                    });
                    return;
                }
                let topics_arg = py_kwarg(&args, "topics", src).or_else(|| {
                    args.iter()
                        .copied()
                        .find(|a| a.kind() != "keyword_argument")
                });
                if let Some(arg) = topics_arg {
                    if arg.kind() == "list" || arg.kind() == "tuple" {
                        for elem in named_children(arg) {
                            if let Some(t) = py_static_string(elem, src) {
                                out.consumer.push(Consumer {
                                    topic: t,
                                    at: at(file, node),
                                    status: "static",
                                    cause: "",
                                });
                            } else {
                                out.consumer.push(Consumer {
                                    topic: String::new(),
                                    at: at(file, node),
                                    status: "unknown",
                                    cause: "DynamicTopic",
                                });
                            }
                        }
                    } else if let Some(t) = py_static_string(arg, src) {
                        out.consumer.push(Consumer {
                            topic: t,
                            at: at(file, node),
                            status: "static",
                            cause: "",
                        });
                    } else {
                        out.consumer.push(Consumer {
                            topic: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicTopic",
                        });
                    }
                }
            }
        }
    });

    out
}

fn py_stub_service(
    func: Node<'_>,
    src: &str,
    pb_modules: &BTreeSet<String>,
    direct_stubs: &BTreeMap<String, String>,
) -> Option<String> {
    if func.kind() == "attribute"
        && let (Some(obj), Some(attr)) = (
            func.child_by_field_name("object"),
            func.child_by_field_name("attribute"),
        )
        && pb_modules.contains(text(obj, src))
    {
        return text(attr, src)
            .strip_suffix("Stub")
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    direct_stubs.get(text(func, src)).cloned()
}

fn py_adder_service(
    func: Node<'_>,
    src: &str,
    pb_modules: &BTreeSet<String>,
    direct_adders: &BTreeMap<String, String>,
) -> Option<String> {
    if func.kind() == "attribute"
        && let (Some(obj), Some(attr)) = (
            func.child_by_field_name("object"),
            func.child_by_field_name("attribute"),
        )
        && pb_modules.contains(text(obj, src))
    {
        return text(attr, src)
            .strip_prefix("add_")
            .and_then(|s| s.strip_suffix("Servicer_to_server"))
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    direct_adders.get(text(func, src)).cloned()
}

fn py_is_ctor(
    func: Node<'_>,
    src: &str,
    modules: &BTreeSet<String>,
    direct: &BTreeSet<String>,
    name: &str,
) -> bool {
    if direct.contains(text(func, src)) {
        return true;
    }
    func.kind() == "attribute"
        && func
            .child_by_field_name("object")
            .is_some_and(|o| modules.contains(text(o, src)))
        && func
            .child_by_field_name("attribute")
            .is_some_and(|a| text(a, src) == name)
}

fn py_kwarg<'a>(args: &[Node<'a>], name: &str, src: &str) -> Option<Node<'a>> {
    for &a in args {
        if a.kind() == "keyword_argument"
            && let (Some(k), Some(v)) = (
                a.child_by_field_name("name"),
                a.child_by_field_name("value"),
            )
            && text(k, src) == name
        {
            return Some(v);
        }
    }
    None
}

fn rb_static_string(node: Node<'_>, src: &str) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    if named_children(node)
        .iter()
        .any(|c| c.kind() == "interpolation")
    {
        return None;
    }
    unquote_simple(text(node, src))
}

fn rb_service_from_scope(raw: &str, suffix: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches("::");
    let parts: Vec<&str> = trimmed.split("::").collect();
    if parts.len() >= 2 && parts[parts.len() - 1] == suffix {
        let svc = parts[parts.len() - 2];
        if !svc.is_empty() {
            return Some(svc.to_string());
        }
    }
    None
}

pub(super) fn collect_ruby(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut has_grpc = false;
    let mut has_services_pb = false;
    let mut has_rdkafka = false;

    walk(root, &mut |node| {
        if node.kind() != "call" {
            return;
        }
        let Some(m) = node.child_by_field_name("method") else {
            return;
        };
        let mname = text(m, src);
        if mname != "require" && mname != "require_relative" {
            return;
        }
        if let Some(args) = node.child_by_field_name("arguments")
            && let Some(first) = named_children(args).first()
            && let Some(val) = rb_static_string(*first, src)
        {
            if val == "grpc" {
                has_grpc = true;
            } else if val.ends_with("_services_pb") {
                has_services_pb = true;
            } else if val == "rdkafka" {
                has_rdkafka = true;
            }
        }
    });

    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut configs: BTreeSet<String> = BTreeSet::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| match node.kind() {
        "class" if has_grpc && has_services_pb => {
            let Some(name_node) = node.child_by_field_name("name") else {
                return;
            };
            let Some(super_node) = node.child_by_field_name("superclass") else {
                return;
            };
            let super_raw = text(super_node, src).trim_start_matches('<').trim();
            let Some(svc) = rb_service_from_scope(super_raw, "Service") else {
                return;
            };
            let class_name = text(name_node, src);
            if let Some(body) = node.child_by_field_name("body") {
                for stmt in named_children(body) {
                    if stmt.kind() == "method"
                        && let Some(mname) = stmt.child_by_field_name("name")
                    {
                        let m = text(mname, src);
                        if m != "initialize" {
                            out.server_candidates.push(ServerCandidate {
                                class_or_type: class_name.to_string(),
                                service: svc.clone(),
                                method: snake_to_pascal(m),
                                at: at(file, stmt),
                                registered_in_file: false,
                            });
                        }
                    }
                }
            }
        }
        "assignment" => {
            let (Some(lhs), Some(rhs)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) else {
                return;
            };
            if lhs.kind() != "identifier" || rhs.kind() != "call" {
                return;
            }
            let var = text(lhs, src).to_string();
            let (Some(recv), Some(m)) = (
                rhs.child_by_field_name("receiver"),
                rhs.child_by_field_name("method"),
            ) else {
                return;
            };
            let recv_text = text(recv, src);
            let mname = text(m, src);
            if has_grpc
                && has_services_pb
                && mname == "new"
                && let Some(svc) = rb_service_from_scope(recv_text, "Stub")
            {
                stubs.insert(var, svc);
            } else if has_rdkafka {
                if recv_text == "Rdkafka::Config" && mname == "new" {
                    configs.insert(var);
                } else if configs.contains(recv_text) && mname == "producer" {
                    producers.insert(var);
                } else if configs.contains(recv_text) && mname == "consumer" {
                    consumers.insert(var);
                }
            }
        }
        _ => {}
    });

    walk(root, &mut |node| {
        if node.kind() != "call" {
            return;
        }
        let (Some(recv), Some(m)) = (
            node.child_by_field_name("receiver"),
            node.child_by_field_name("method"),
        ) else {
            return;
        };
        let recv_name = text(recv, src);
        let mname = text(m, src);
        let args = node
            .child_by_field_name("arguments")
            .map(named_children)
            .unwrap_or_default();

        if has_grpc && has_services_pb && mname == "handle" && !args.is_empty() {
            out.registrations.push(Registration {
                class_or_type: text(args[0], src).to_string(),
                service: None,
            });
            return;
        }

        if let Some(svc) = stubs.get(recv_name) {
            if mname == "public_send" || mname == "send" {
                if let Some(arg0) = args.first() {
                    if let Some(s) = rb_static_string(*arg0, src) {
                        out.rpc_client.push(RpcClient {
                            service: svc.clone(),
                            method: snake_to_pascal(&s),
                            at: at(file, node),
                            status: "static",
                            cause: "",
                        });
                    } else {
                        out.rpc_client.push(RpcClient {
                            service: svc.clone(),
                            method: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicMethod",
                        });
                    }
                }
            } else {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: snake_to_pascal(mname),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
            }
            return;
        }

        if producers.contains(recv_name) && mname == "produce" {
            for arg in &args {
                if arg.kind() == "pair"
                    && let (Some(k), Some(v)) = (
                        arg.child_by_field_name("key"),
                        arg.child_by_field_name("value"),
                    )
                    && text(k, src) == "topic"
                {
                    if let Some(t) = rb_static_string(v, src) {
                        out.producer.push(Producer {
                            topic: t,
                            at: at(file, node),
                            status: "static",
                            cause: "",
                        });
                    } else {
                        out.producer.push(Producer {
                            topic: String::new(),
                            at: at(file, node),
                            status: "unknown",
                            cause: "DynamicTopic",
                        });
                    }
                }
            }
            return;
        }

        if consumers.contains(recv_name) && mname == "subscribe" {
            for arg in &args {
                if arg.kind() == "regex" {
                    out.consumer.push(Consumer {
                        topic: String::new(),
                        at: at(file, node),
                        status: "unknown",
                        cause: "PatternTopic",
                    });
                } else if let Some(t) = rb_static_string(*arg, src) {
                    out.consumer.push(Consumer {
                        topic: t,
                        at: at(file, node),
                        status: "static",
                        cause: "",
                    });
                } else {
                    out.consumer.push(Consumer {
                        topic: String::new(),
                        at: at(file, node),
                        status: "unknown",
                        cause: "DynamicTopic",
                    });
                }
            }
        }
    });

    out
}
