use super::extract::{children, field, text};
use super::paths::literal;
use std::collections::BTreeMap;
use tree_sitter::Node;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Binding {
    Express,
    Router,
    Axios,
    FastApi,
    Flask,
    Subrouter,
    Requests,
    Httpx,
    App,
    FastApp,
    FlaskApp,
    Mounted,
    Local,
}

use Binding::*;

#[derive(Clone, Copy)]
enum Definition<'a> {
    Known(Binding),
    Required(Node<'a>, Binding),
    Factory(Node<'a>),
}

/// A shadowing declaration counts even when its initializer is unsupported.
/// Multiple definitions in one scope do not establish a unique binding.
pub(super) struct Bindings<'a> {
    source: &'a str,
    python: bool,
    scopes: BTreeMap<usize, BTreeMap<&'a str, Definition<'a>>>,
}

fn function(kind: &str) -> bool {
    matches!(
        kind,
        "function_declaration"
            | "function_expression"
            | "arrow_function"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
            | "function_definition"
            | "lambda"
    )
}

impl<'a> Bindings<'a> {
    pub fn new(source: &'a str, python: bool) -> Self {
        Self {
            source,
            python,
            scopes: BTreeMap::new(),
        }
    }

    fn define(&mut self, mut scope: Node<'a>, name: Node<'a>, value: Definition<'a>, hoist: bool) {
        while let Some(parent) = scope.parent() {
            let kind = scope.kind();
            if function(kind)
                || (self.python && kind == "class_definition")
                || (!self.python
                    && !hoist
                    && matches!(
                        kind,
                        "statement_block"
                            | "for_statement"
                            | "for_in_statement"
                            | "catch_clause"
                            | "switch_body"
                    ))
            {
                break;
            }
            scope = parent;
        }
        self.scopes
            .entry(scope.id())
            .or_default()
            .entry(text(name, self.source))
            .and_modify(|v| *v = Definition::Known(Local))
            .or_insert(value);
    }

    fn pattern(&mut self, scope: Node<'a>, node: Node<'a>, hoist: bool) {
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                self.define(scope, node, Definition::Known(Local), hoist)
            }
            "pair_pattern"
            | "assignment_pattern"
            | "required_parameter"
            | "optional_parameter"
            | "default_parameter"
            | "typed_parameter"
            | "typed_default_parameter" => {
                if let Some(name) = field(node, "pattern")
                    .or_else(|| field(node, "left"))
                    .or_else(|| field(node, "name"))
                    .or_else(|| field(node, "value"))
                    .or_else(|| node.named_child(0))
                {
                    self.pattern(scope, name, hoist);
                }
            }
            "formal_parameters"
            | "parameters"
            | "lambda_parameters"
            | "rest_pattern"
            | "object_pattern"
            | "array_pattern"
            | "list_pattern"
            | "tuple_pattern"
            | "list_splat_pattern"
            | "dictionary_splat_pattern"
            | "pattern_list" => {
                for child in children(node) {
                    self.pattern(scope, child, hoist);
                }
            }
            _ => {}
        }
    }

    pub fn observe(&mut self, node: Node<'a>) {
        let Some(parent) = node.parent() else { return };
        let kind = node.kind();
        if function(kind) {
            if let Some(params) = field(node, "parameters").or_else(|| field(node, "parameter")) {
                self.pattern(node, params, false);
            }
            if let Some(name) = field(node, "name")
                && kind != "method_definition"
            {
                let scope = if matches!(kind, "function_expression" | "generator_function") {
                    node
                } else {
                    parent
                };
                self.pattern(scope, name, false);
            }
        }
        match kind {
            "import_statement" | "import_from_statement" if self.python => self.python_import(node),
            "import_statement" => self.js_import(node),
            "class_declaration" | "class_definition" => {
                if let Some(name) = field(node, "name") {
                    self.pattern(parent, name, false);
                }
            }
            "variable_declarator"
            | "assignment"
            | "assignment_expression"
            | "augmented_assignment" => {
                let Some(name) = field(node, "name").or_else(|| field(node, "left")) else {
                    return;
                };
                let hoist = parent.kind() == "variable_declaration";
                let is_const = field(parent, "kind").is_some_and(|n| n.kind() == "const");
                let value = field(node, "value").or_else(|| field(node, "right"));
                if let Some(call) = value
                    && !self.python
                    && is_const
                    && name.kind() == "object_pattern"
                    && self.require(call)
                {
                    for key in children(name) {
                        if text(key, self.source) == "Router" {
                            self.define(parent, key, Definition::Required(call, Router), false);
                        } else {
                            self.pattern(parent, key, false);
                        }
                    }
                } else if name.kind() == "identifier" {
                    let def = match value {
                        Some(n) if is_const && self.require(n) => Definition::Required(n, Express),
                        Some(n)
                            if (self.python || is_const)
                                && matches!(n.kind(), "call" | "call_expression") =>
                        {
                            Definition::Factory(n)
                        }
                        _ => Definition::Known(Local),
                    };
                    self.define(parent, name, def, hoist);
                } else {
                    self.pattern(parent, name, hoist);
                }
            }
            "catch_clause" | "for_in_statement" | "for_statement" | "for_in_clause" => {
                if let Some(name) = field(node, "parameter").or_else(|| field(node, "left")) {
                    self.pattern(node, name, false);
                }
            }
            _ => {}
        }
    }

    fn require(&self, call: Node<'a>) -> bool {
        field(call, "function").is_some_and(|f| text(f, self.source) == "require")
            && field(call, "arguments")
                .and_then(|a| a.named_child(0))
                .and_then(|n| literal(n, self.source))
                .as_deref()
                == Some("express")
    }

    fn js_import(&mut self, node: Node<'a>) {
        let type_only = node.children(&mut node.walk()).any(|c| c.kind() == "type");
        let module = field(node, "source")
            .filter(|_| !type_only)
            .and_then(|s| literal(s, self.source));
        let Some(clause) = children(node)
            .into_iter()
            .find(|c| c.kind() == "import_clause")
        else {
            return;
        };
        for item in children(clause) {
            if item.kind() == "identifier" {
                let value = match module.as_deref() {
                    Some("express") => Express,
                    Some("axios") => Axios,
                    _ => Local,
                };
                self.define(node, item, Definition::Known(value), false);
            } else {
                for entry in children(item) {
                    let Some(name) = field(entry, "name")
                        .or_else(|| (entry.kind() == "identifier").then_some(entry))
                    else {
                        continue;
                    };
                    let alias = field(entry, "alias").unwrap_or(name);
                    let value = if module.as_deref() == Some("express")
                        && text(name, self.source) == "Router"
                    {
                        Router
                    } else {
                        Local
                    };
                    self.define(node, alias, Definition::Known(value), false);
                }
            }
        }
    }

    fn python_import(&mut self, node: Node<'a>) {
        let module = field(node, "module_name");
        for item in children(node) {
            if Some(item) == module {
                continue;
            }
            let name = field(item, "name").unwrap_or(item);
            let local = field(item, "alias").unwrap_or(name);
            let value = match (
                module.map(|m| text(m, self.source)),
                text(name, self.source),
            ) {
                (None, "requests") => Requests,
                (None, "httpx") => Httpx,
                (Some("fastapi"), "FastAPI") => FastApi,
                (Some("flask"), "Flask") => Flask,
                (Some("fastapi"), "APIRouter") | (Some("flask"), "Blueprint") => Subrouter,
                _ => Local,
            };
            self.define(node, local, Definition::Known(value), false);
        }
    }

    fn lookup(&self, mut site: Node<'a>, name: &str) -> Option<Definition<'a>> {
        let mut crossed_function = false;
        loop {
            // Python methods do not close over the class namespace.
            if crossed_function && site.kind() == "class_definition" {
                site = site.parent()?;
                continue;
            }
            if let Some(value) = self.scopes.get(&site.id()).and_then(|s| s.get(name)) {
                return Some(*value);
            }
            crossed_function |= self.python && function(site.kind());
            site = site.parent()?;
        }
    }

    pub fn resolve(&self, id: Node<'a>) -> Option<Binding> {
        let call = match self.lookup(id, text(id, self.source))? {
            Definition::Known(v) => return Some(v),
            Definition::Required(..) => return Some(Local),
            Definition::Factory(call) => call,
        };
        // Resolve constructors at their definition, not at a later use site.
        let Some(f) = field(call, "function") else {
            return Some(Local);
        };
        let (object, member) = match (field(f, "object"), field(f, "property")) {
            (Some(obj), Some(prop)) => (obj, Some(text(prop, self.source))),
            _ => (f, None),
        };
        let constructor = match self.lookup(call, text(object, self.source)) {
            Some(Definition::Known(v)) => v,
            Some(Definition::Required(site, v)) if self.lookup(site, "require").is_none() => v,
            _ => Local,
        };
        let value = match (constructor, member) {
            (Express, None) => App,
            (Express, Some("Router")) | (Router | Subrouter, None) => Mounted,
            (FastApi, None) => FastApp,
            (Flask, None) => FlaskApp,
            _ => Local,
        };
        Some(value)
    }
}
