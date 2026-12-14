use super::extract::{at, capitalize_first, named_children, text, unquote_simple, walk};
use super::{Consumer, FileFindings, Producer, Registration, RpcClient, ServerCandidate};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

fn strip_csharp_async(method: &str) -> String {
    method
        .strip_suffix("Async")
        .filter(|s| !s.is_empty())
        .unwrap_or(method)
        .to_string()
}

pub(super) fn collect_go(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut pb_pkgs: BTreeSet<String> = BTreeSet::new();
    let mut sarama_alias: Option<String> = None;

    walk(root, &mut |node| {
        if node.kind() != "import_spec" {
            return;
        }
        let Some(path_node) = node.child_by_field_name("path") else {
            return;
        };
        let Some(path) = unquote_simple(text(path_node, src)) else {
            return;
        };
        let alias = node
            .child_by_field_name("name")
            .map(|n| text(n, src).to_string())
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
        if path.ends_with("/sarama") || path == "sarama" {
            sarama_alias = Some(alias);
        } else if path != "google.golang.org/grpc" && path.contains('/') {
            pb_pkgs.insert(alias);
        }
    });

    let mut server_types: BTreeMap<String, String> = BTreeMap::new();
    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| match node.kind() {
        "type_spec" => {
            let (Some(name_node), Some(ty_node)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("type"),
            ) else {
                return;
            };
            if ty_node.kind() != "struct_type" {
                return;
            }
            walk(ty_node, &mut |f| {
                if f.kind() == "qualified_type"
                    && let (Some(pkg), Some(ident)) = (
                        f.child_by_field_name("package"),
                        f.child_by_field_name("name"),
                    )
                    && pb_pkgs.contains(text(pkg, src))
                    && let Some(svc) = text(ident, src)
                        .strip_prefix("Unimplemented")
                        .and_then(|s| s.strip_suffix("Server"))
                    && !svc.is_empty()
                {
                    server_types.insert(text(name_node, src).to_string(), svc.to_string());
                }
            });
        }
        "parameter_declaration" => {
            let Some(ref sa) = sarama_alias else {
                return;
            };
            let Some(ty) = node.child_by_field_name("type") else {
                return;
            };
            let ty_text = text(ty, src).trim_start_matches('*');
            let is_prod =
                ty_text == format!("{sa}.SyncProducer") || ty_text == format!("{sa}.AsyncProducer");
            let is_cons = ty_text == format!("{sa}.Consumer");
            if !is_prod && !is_cons {
                return;
            }
            let mut cursor = node.walk();
            for name in node.children_by_field_name("name", &mut cursor) {
                let n = text(name, src).to_string();
                if is_prod {
                    producers.insert(n);
                } else {
                    consumers.insert(n);
                }
            }
        }
        "short_var_declaration" | "assignment_statement" => {
            let (Some(lhs), Some(rhs)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) else {
                return;
            };
            let lefts = named_children(lhs);
            let rights = named_children(rhs);
            for (l, r) in lefts.into_iter().zip(rights) {
                if l.kind() != "identifier" || r.kind() != "call_expression" {
                    continue;
                }
                if let Some(func) = r.child_by_field_name("function")
                    && func.kind() == "selector_expression"
                    && let (Some(op), Some(field)) = (
                        func.child_by_field_name("operand"),
                        func.child_by_field_name("field"),
                    )
                    && pb_pkgs.contains(text(op, src))
                    && let Some(svc) = text(field, src)
                        .strip_prefix("New")
                        .and_then(|s| s.strip_suffix("Client"))
                    && !svc.is_empty()
                {
                    stubs.insert(text(l, src).to_string(), svc.to_string());
                }
            }
        }
        _ => {}
    });

    walk(root, &mut |node| match node.kind() {
        "method_declaration" => {
            let (Some(recv), Some(name)) = (
                node.child_by_field_name("receiver"),
                node.child_by_field_name("name"),
            ) else {
                return;
            };
            let mut recv_ty = None;
            walk(recv, &mut |n| {
                if n.kind() == "type_identifier" && recv_ty.is_none() {
                    recv_ty = Some(text(n, src).to_string());
                }
            });
            if let Some(ty) = recv_ty
                && let Some(svc) = server_types.get(&ty)
            {
                out.server_candidates.push(ServerCandidate {
                    class_or_type: ty,
                    service: svc.clone(),
                    method: text(name, src).to_string(),
                    at: at(file, node),
                    registered_in_file: false,
                });
            }
        }
        "call_expression" => {
            let Some(func) = node.child_by_field_name("function") else {
                return;
            };
            if func.kind() != "selector_expression" {
                return;
            }
            let (Some(op), Some(field)) = (
                func.child_by_field_name("operand"),
                func.child_by_field_name("field"),
            ) else {
                return;
            };
            let op_name = text(op, src);
            let field_name = text(field, src);
            let args = node
                .child_by_field_name("arguments")
                .map(named_children)
                .unwrap_or_default();

            if pb_pkgs.contains(op_name)
                && let Some(svc) = field_name
                    .strip_prefix("Register")
                    .and_then(|s| s.strip_suffix("Server"))
                && !svc.is_empty()
                && args.len() >= 2
            {
                let mut reg_ty = None;
                walk(args[1], &mut |n| {
                    if n.kind() == "type_identifier" && reg_ty.is_none() {
                        reg_ty = Some(text(n, src).to_string());
                    }
                });
                if let Some(class_or_type) = reg_ty {
                    out.registrations.push(Registration {
                        class_or_type,
                        service: Some(svc.to_string()),
                    });
                }
                return;
            }

            if let Some(svc) = stubs.get(op_name) {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: field_name.to_string(),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
                return;
            }

            if producers.contains(op_name) && field_name == "SendMessage" {
                if let Some(arg0) = args.first() {
                    let mut found_topic: Option<Option<String>> = None;
                    walk(*arg0, &mut |n| {
                        if n.kind() == "keyed_element" {
                            let children = named_children(n);
                            if children.len() >= 2 && text(children[0], src) == "Topic" {
                                found_topic = Some(go_static_string(children[1], src));
                            }
                        }
                    });
                    if let Some(topic_opt) = found_topic {
                        if let Some(t) = topic_opt {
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

            if consumers.contains(op_name)
                && field_name == "ConsumePartition"
                && let Some(arg0) = args.first()
            {
                if let Some(t) = go_static_string(*arg0, src) {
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
        _ => {}
    });

    out
}

fn go_static_string(node: Node<'_>, src: &str) -> Option<String> {
    let inner = if node.kind() == "literal_element" {
        named_children(node).into_iter().next()?
    } else {
        node
    };
    match inner.kind() {
        "interpreted_string_literal" | "raw_string_literal" => {
            let raw = text(inner, src);
            unquote_simple(raw).or_else(|| {
                raw.strip_prefix('`')
                    .and_then(|v| v.strip_suffix('`'))
                    .map(str::to_string)
            })
        }
        _ => None,
    }
}

pub(super) fn collect_java(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut grpc_classes: BTreeMap<String, String> = BTreeMap::new();
    let mut has_kafka_template = false;
    let mut has_kafka_listener = false;

    walk(root, &mut |node| {
        if node.kind() != "import_declaration" {
            return;
        }
        let raw = text(node, src)
            .trim()
            .trim_start_matches("import")
            .trim()
            .trim_end_matches(';')
            .trim();
        if raw == "org.springframework.kafka.core.KafkaTemplate" {
            has_kafka_template = true;
        } else if raw == "org.springframework.kafka.annotation.KafkaListener" {
            has_kafka_listener = true;
        } else if let Some(last) = raw.rsplit('.').next()
            && let Some(svc) = last.strip_suffix("Grpc")
            && !svc.is_empty()
        {
            grpc_classes.insert(last.to_string(), svc.to_string());
        }
    });

    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| match node.kind() {
        "field_declaration" | "local_variable_declaration" => {
            let Some(ty) = node.child_by_field_name("type") else {
                return;
            };
            let ty_text = text(ty, src);
            let is_kt = has_kafka_template
                && (ty_text == "KafkaTemplate" || ty_text.starts_with("KafkaTemplate<"));
            let mut cursor = node.walk();
            for decl in node.children_by_field_name("declarator", &mut cursor) {
                let Some(name) = decl.child_by_field_name("name") else {
                    continue;
                };
                let var = text(name, src).to_string();
                if is_kt {
                    producers.insert(var.clone());
                }
                if let Some(val) = decl.child_by_field_name("value")
                    && val.kind() == "method_invocation"
                    && let (Some(obj), Some(m)) = (
                        val.child_by_field_name("object"),
                        val.child_by_field_name("name"),
                    )
                    && let Some(svc) = grpc_classes.get(text(obj, src))
                    && matches!(
                        text(m, src),
                        "newBlockingStub" | "newStub" | "newFutureStub"
                    )
                {
                    stubs.insert(var, svc.clone());
                }
            }
        }
        "formal_parameter" => {
            if !has_kafka_template {
                return;
            }
            if let (Some(ty), Some(name)) = (
                node.child_by_field_name("type"),
                node.child_by_field_name("name"),
            ) {
                let ty_text = text(ty, src);
                if ty_text == "KafkaTemplate" || ty_text.starts_with("KafkaTemplate<") {
                    producers.insert(text(name, src).to_string());
                }
            }
        }
        "class_declaration" => {
            let (Some(name_node), Some(super_node), Some(body)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("superclass"),
                node.child_by_field_name("body"),
            ) else {
                return;
            };
            let super_text = text(super_node, src).trim_start_matches("extends").trim();
            let Some((grpc_cls, base_cls)) = super_text.split_once('.') else {
                return;
            };
            if !base_cls.ends_with("ImplBase") {
                return;
            }
            let Some(svc) = grpc_classes.get(grpc_cls) else {
                return;
            };
            let class_name = text(name_node, src);
            for member in named_children(body) {
                if member.kind() == "method_declaration" {
                    let has_override = named_children(member)
                        .iter()
                        .any(|c| c.kind() == "modifiers" && text(*c, src).contains("@Override"));
                    if has_override && let Some(mname) = member.child_by_field_name("name") {
                        out.server_candidates.push(ServerCandidate {
                            class_or_type: class_name.to_string(),
                            service: svc.clone(),
                            method: capitalize_first(text(mname, src)),
                            at: at(file, member),
                            registered_in_file: false,
                        });
                    }
                }
            }
        }
        _ => {}
    });

    walk(root, &mut |node| match node.kind() {
        "method_invocation" => {
            let Some(m) = node.child_by_field_name("name") else {
                return;
            };
            let mname = text(m, src);
            let args = node
                .child_by_field_name("arguments")
                .map(named_children)
                .unwrap_or_default();

            if mname == "addService"
                && let Some(arg0) = args.first()
                && arg0.kind() == "object_creation_expression"
                && let Some(ty) = arg0.child_by_field_name("type")
            {
                out.registrations.push(Registration {
                    class_or_type: text(ty, src).to_string(),
                    service: None,
                });
                return;
            }

            if let Some(obj) = node.child_by_field_name("object") {
                let obj_name = text(obj, src);
                if let Some(svc) = stubs.get(obj_name) {
                    out.rpc_client.push(RpcClient {
                        service: svc.clone(),
                        method: capitalize_first(mname),
                        at: at(file, node),
                        status: "static",
                        cause: "",
                    });
                    return;
                }
                if producers.contains(obj_name)
                    && mname == "send"
                    && let Some(arg0) = args.first()
                {
                    if let Some(t) = java_static_string(*arg0, src) {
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
        }
        "annotation" if has_kafka_listener => {
            if let Some(name) = node.child_by_field_name("name")
                && text(name, src) == "KafkaListener"
                && let Some(args) = node.child_by_field_name("arguments")
            {
                for pair in named_children(args) {
                    if pair.kind() == "element_value_pair"
                        && let (Some(k), Some(v)) = (
                            pair.child_by_field_name("key"),
                            pair.child_by_field_name("value"),
                        )
                    {
                        match text(k, src) {
                            "topicPattern" => {
                                out.consumer.push(Consumer {
                                    topic: String::new(),
                                    at: at(file, node),
                                    status: "unknown",
                                    cause: "PatternTopic",
                                });
                            }
                            "topics" => {
                                if v.kind() == "element_value_array_initializer" {
                                    for elem in named_children(v) {
                                        push_java_consumer(
                                            elem,
                                            node,
                                            file,
                                            src,
                                            &mut out.consumer,
                                        );
                                    }
                                } else {
                                    push_java_consumer(v, node, file, src, &mut out.consumer);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        _ => {}
    });

    out
}

fn java_static_string(node: Node<'_>, src: &str) -> Option<String> {
    if node.kind() == "string_literal" {
        unquote_simple(text(node, src))
    } else {
        None
    }
}

fn push_java_consumer(
    val: Node<'_>,
    ann: Node<'_>,
    file: &str,
    src: &str,
    out: &mut Vec<Consumer>,
) {
    if let Some(t) = java_static_string(val, src) {
        out.push(Consumer {
            topic: t,
            at: at(file, ann),
            status: "static",
            cause: "",
        });
    } else {
        out.push(Consumer {
            topic: String::new(),
            at: at(file, ann),
            status: "unknown",
            cause: "DynamicTopic",
        });
    }
}

pub(super) fn collect_csharp(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut has_grpc = false;
    let mut has_generated_using = false;
    let mut has_confluent_kafka = false;

    walk(root, &mut |node| {
        if node.kind() != "using_directive" {
            return;
        }
        let raw = text(node, src)
            .trim()
            .trim_start_matches("using")
            .trim()
            .trim_end_matches(';')
            .trim();
        if raw == "Grpc.Core" || raw.starts_with("Grpc.") {
            has_grpc = true;
        } else if raw == "Confluent.Kafka" {
            has_confluent_kafka = true;
        } else if !raw.starts_with("System") && !raw.starts_with("Microsoft.") {
            has_generated_using = true;
        }
    });

    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut producers: BTreeSet<String> = BTreeSet::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| match node.kind() {
        "class_declaration" if has_grpc && has_generated_using => {
            let (Some(name_node), Some(body)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("body"),
            ) else {
                return;
            };
            let mut matched_service = None;
            for child in named_children(node) {
                if child.kind() == "base_list" {
                    let base_text = text(child, src).trim_start_matches(':').trim();
                    for part in base_text.split(',') {
                        let p = part.trim();
                        if let Some((svc, base)) = p.split_once('.')
                            && base == format!("{svc}Base")
                            && !svc.is_empty()
                        {
                            matched_service = Some(svc.to_string());
                        }
                    }
                }
            }
            let Some(svc) = matched_service else {
                return;
            };
            let class_name = text(name_node, src);
            for member in named_children(body) {
                if member.kind() == "method_declaration" {
                    let mods: Vec<&str> = named_children(member)
                        .into_iter()
                        .filter(|c| c.kind() == "modifier")
                        .map(|c| text(c, src))
                        .collect();
                    if mods.contains(&"public")
                        && mods.contains(&"override")
                        && let Some(mname) = member.child_by_field_name("name")
                    {
                        out.server_candidates.push(ServerCandidate {
                            class_or_type: class_name.to_string(),
                            service: svc.clone(),
                            method: text(mname, src).to_string(),
                            at: at(file, member),
                            registered_in_file: false,
                        });
                    }
                }
            }
        }
        "parameter" if has_confluent_kafka => {
            if let (Some(ty), Some(name)) = (
                node.child_by_field_name("type"),
                node.child_by_field_name("name"),
            ) {
                let ty_text = text(ty, src);
                if ty_text.starts_with("IProducer<") {
                    producers.insert(text(name, src).to_string());
                } else if ty_text.starts_with("IConsumer<") {
                    consumers.insert(text(name, src).to_string());
                }
            }
        }
        "variable_declarator" if has_grpc && has_generated_using => {
            let name_node = node.child_by_field_name("name").or_else(|| {
                named_children(node)
                    .into_iter()
                    .find(|c| c.kind() == "identifier")
            });
            let Some(name_node) = name_node else {
                return;
            };
            let mut found_svc = None;
            walk(node, &mut |n| {
                if n.kind() == "object_creation_expression"
                    && let Some(ty) = n.child_by_field_name("type")
                    && let Some((svc, cls)) = text(ty, src).split_once('.')
                    && cls == format!("{svc}Client")
                    && !svc.is_empty()
                {
                    found_svc = Some(svc.to_string());
                }
            });
            if let Some(svc) = found_svc {
                stubs.insert(text(name_node, src).to_string(), svc);
            }
        }
        _ => {}
    });

    walk(root, &mut |node| {
        if node.kind() != "invocation_expression" {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        if func.kind() != "member_access_expression" {
            return;
        }
        let (Some(obj), Some(name)) = (
            func.child_by_field_name("expression"),
            func.child_by_field_name("name"),
        ) else {
            return;
        };
        let obj_name = text(obj, src);
        let name_text = text(name, src);

        if has_grpc
            && has_generated_using
            && name.kind() == "generic_name"
            && name_text.starts_with("MapGrpcService<")
        {
            if let Some(inner) = name_text
                .strip_prefix("MapGrpcService<")
                .and_then(|s| s.strip_suffix('>'))
            {
                out.registrations.push(Registration {
                    class_or_type: inner.trim().to_string(),
                    service: None,
                });
            }
            return;
        }

        let args = node
            .child_by_field_name("arguments")
            .map(named_children)
            .unwrap_or_default();

        if let Some(svc) = stubs.get(obj_name) {
            out.rpc_client.push(RpcClient {
                service: svc.clone(),
                method: strip_csharp_async(name_text),
                at: at(file, node),
                status: "static",
                cause: "",
            });
            return;
        }

        if producers.contains(obj_name) && (name_text == "ProduceAsync" || name_text == "Produce") {
            if let Some(arg0) = args
                .first()
                .and_then(|a| named_children(*a).into_iter().next())
            {
                if let Some(t) = csharp_static_string(arg0, src) {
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
            && name_text == "Subscribe"
            && let Some(arg0) = args
                .first()
                .and_then(|a| named_children(*a).into_iter().next())
        {
            if let Some(t) = csharp_static_string(arg0, src) {
                if t.starts_with('^') {
                    out.consumer.push(Consumer {
                        topic: String::new(),
                        at: at(file, node),
                        status: "unknown",
                        cause: "PatternTopic",
                    });
                } else {
                    out.consumer.push(Consumer {
                        topic: t,
                        at: at(file, node),
                        status: "static",
                        cause: "",
                    });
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
    });

    out
}

fn csharp_static_string(node: Node<'_>, src: &str) -> Option<String> {
    match node.kind() {
        "string_literal" | "verbatim_string_literal" => unquote_simple(text(node, src)),
        _ => None,
    }
}

enum PhpTopic {
    Static(String),
    Dynamic,
}

pub(super) fn collect_php(root: Node<'_>, file: &str, src: &str) -> FileFindings {
    let mut out = FileFindings::default();
    let mut grpc_interfaces: BTreeMap<String, String> = BTreeMap::new();
    let mut grpc_clients: BTreeMap<String, String> = BTreeMap::new();
    let mut rdkafka_producer_types: BTreeSet<String> = BTreeSet::new();
    let mut rdkafka_consumer_types: BTreeSet<String> = BTreeSet::new();

    walk(root, &mut |node| {
        if node.kind() != "namespace_use_clause" {
            return;
        }
        let raw = text(node, src).trim();
        let (fqn, alias) = match raw.split_once(" as ") {
            Some((f, a)) => (f.trim(), a.trim()),
            None => (raw, raw.rsplit('\\').next().unwrap_or(raw)),
        };
        let orig = fqn.rsplit('\\').next().unwrap_or(fqn);
        if fqn == "RdKafka\\Producer" {
            rdkafka_producer_types.insert(alias.to_string());
        } else if fqn == "RdKafka\\KafkaConsumer" {
            rdkafka_consumer_types.insert(alias.to_string());
        } else if let Some(svc) = orig.strip_suffix("Interface")
            && !svc.is_empty()
        {
            grpc_interfaces.insert(alias.to_string(), svc.to_string());
        } else if let Some(svc) = orig.strip_suffix("Client")
            && !svc.is_empty()
        {
            grpc_clients.insert(alias.to_string(), svc.to_string());
        }
    });

    let mut stubs: BTreeMap<String, String> = BTreeMap::new();
    let mut rk_producers: BTreeSet<String> = BTreeSet::new();
    let mut topic_handles: BTreeMap<String, PhpTopic> = BTreeMap::new();
    let mut consumers: BTreeSet<String> = BTreeSet::new();

    // Pass 1: classes, params, stub/producer/consumer bindings
    walk(root, &mut |node| match node.kind() {
        "class_declaration" => {
            let (Some(name_node), Some(body)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("body"),
            ) else {
                return;
            };
            let mut matched_service = None;
            for child in named_children(node) {
                if child.kind() == "class_interface_clause" {
                    for iface in named_children(child) {
                        if let Some(svc) = grpc_interfaces.get(text(iface, src)) {
                            matched_service = Some(svc.clone());
                        }
                    }
                }
            }
            let Some(svc) = matched_service else {
                return;
            };
            let class_name = text(name_node, src);
            for member in named_children(body) {
                if member.kind() == "method_declaration"
                    && let Some(mname) = member.child_by_field_name("name")
                {
                    let m = text(mname, src);
                    if !m.starts_with("__") {
                        out.server_candidates.push(ServerCandidate {
                            class_or_type: class_name.to_string(),
                            service: svc.clone(),
                            method: m.to_string(),
                            at: at(file, member),
                            registered_in_file: false,
                        });
                    }
                }
            }
        }
        "simple_parameter" => {
            if let (Some(ty), Some(name)) = (
                node.child_by_field_name("type"),
                node.child_by_field_name("name"),
            ) {
                let ty_text = text(ty, src);
                let var = text(name, src).to_string();
                if rdkafka_producer_types.contains(ty_text) {
                    rk_producers.insert(var);
                } else if rdkafka_consumer_types.contains(ty_text) {
                    consumers.insert(var);
                }
            }
        }
        "assignment_expression" => {
            let (Some(lhs), Some(rhs)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) else {
                return;
            };
            if lhs.kind() != "variable_name" {
                return;
            }
            let var = text(lhs, src).to_string();
            if rhs.kind() == "object_creation_expression" {
                for c in named_children(rhs) {
                    if c.kind() == "name" || c.kind() == "qualified_name" {
                        let cname = text(c, src);
                        if let Some(svc) = grpc_clients.get(cname) {
                            stubs.insert(var, svc.clone());
                        } else if rdkafka_producer_types.contains(cname) {
                            rk_producers.insert(var);
                        } else if rdkafka_consumer_types.contains(cname) {
                            consumers.insert(var);
                        }
                        break;
                    }
                }
            }
        }
        _ => {}
    });

    // Pass 2: $topic = $rk->newTopic(...)
    walk(root, &mut |node| {
        if node.kind() != "assignment_expression" {
            return;
        }
        let (Some(lhs), Some(rhs)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            return;
        };
        if lhs.kind() != "variable_name" || rhs.kind() != "member_call_expression" {
            return;
        }
        if let (Some(obj), Some(name)) = (
            rhs.child_by_field_name("object"),
            rhs.child_by_field_name("name"),
        ) && rk_producers.contains(text(obj, src))
            && text(name, src) == "newTopic"
            && let Some(arg0) = php_call_args(rhs).first()
        {
            let topic = match php_static_string(*arg0, src) {
                Some(t) => PhpTopic::Static(t),
                None => PhpTopic::Dynamic,
            };
            topic_handles.insert(text(lhs, src).to_string(), topic);
        }
    });

    // Pass 3: calls
    walk(root, &mut |node| {
        if node.kind() != "member_call_expression" {
            return;
        }
        let (Some(obj), Some(name)) = (
            node.child_by_field_name("object"),
            node.child_by_field_name("name"),
        ) else {
            return;
        };
        let obj_name = text(obj, src);
        let name_text = text(name, src);
        let args = php_call_args(node);

        if name_text == "registerService" && args.len() >= 2 {
            let iface_svc = text(args[0], src)
                .strip_suffix("::class")
                .and_then(|iface| grpc_interfaces.get(iface).cloned());
            if let Some(svc) = iface_svc
                && args[1].kind() == "object_creation_expression"
                && let Some(cls) = named_children(args[1])
                    .into_iter()
                    .find(|c| c.kind() == "name" || c.kind() == "qualified_name")
            {
                out.registrations.push(Registration {
                    class_or_type: text(cls, src).to_string(),
                    service: Some(svc),
                });
            }
            return;
        }

        if let Some(svc) = stubs.get(obj_name) {
            if name.kind() == "variable_name" {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: String::new(),
                    at: at(file, node),
                    status: "unknown",
                    cause: "DynamicMethod",
                });
            } else {
                out.rpc_client.push(RpcClient {
                    service: svc.clone(),
                    method: name_text.to_string(),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                });
            }
            return;
        }

        if name_text == "produce"
            && let Some(topic) = topic_handles.get(obj_name)
        {
            match topic {
                PhpTopic::Static(t) => out.producer.push(Producer {
                    topic: t.clone(),
                    at: at(file, node),
                    status: "static",
                    cause: "",
                }),
                PhpTopic::Dynamic => out.producer.push(Producer {
                    topic: String::new(),
                    at: at(file, node),
                    status: "unknown",
                    cause: "DynamicTopic",
                }),
            }
            return;
        }

        if consumers.contains(obj_name)
            && name_text == "subscribe"
            && let Some(arg0) = args.first()
        {
            if arg0.kind() == "array_creation_expression" {
                for elem in named_children(*arg0) {
                    let val = named_children(elem).into_iter().last().unwrap_or(elem);
                    push_php_consumer(val, node, file, src, &mut out.consumer);
                }
            } else {
                push_php_consumer(*arg0, node, file, src, &mut out.consumer);
            }
        }
    });

    out
}

fn php_call_args(call: Node<'_>) -> Vec<Node<'_>> {
    let Some(args) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    named_children(args)
        .into_iter()
        .filter_map(|a| {
            if a.kind() == "argument" {
                named_children(a).into_iter().last()
            } else {
                Some(a)
            }
        })
        .collect()
}

fn php_static_string(node: Node<'_>, src: &str) -> Option<String> {
    match node.kind() {
        "string" => unquote_simple(text(node, src)),
        "encapsed_string" => {
            if named_children(node)
                .iter()
                .all(|c| c.kind() == "string_content")
            {
                unquote_simple(text(node, src))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn push_php_consumer(
    val: Node<'_>,
    call_node: Node<'_>,
    file: &str,
    src: &str,
    out: &mut Vec<Consumer>,
) {
    if let Some(t) = php_static_string(val, src) {
        if t.starts_with('^') {
            out.push(Consumer {
                topic: String::new(),
                at: at(file, call_node),
                status: "unknown",
                cause: "PatternTopic",
            });
        } else {
            out.push(Consumer {
                topic: t,
                at: at(file, call_node),
                status: "static",
                cause: "",
            });
        }
    } else {
        out.push(Consumer {
            topic: String::new(),
            at: at(file, call_node),
            status: "unknown",
            cause: "DynamicTopic",
        });
    }
}
