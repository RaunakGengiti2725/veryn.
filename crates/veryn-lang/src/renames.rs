//! Names that a file gives to something it imports, read from the syntax alone. This is
//! provenance for a listing and never supports a finding or a proof: scopes are ignored,
//! so a local variable with the same name is taken for the import too.
use crate::universal::{self, Grammar, Location};
use tree_sitter::Node;

/// `import { name as local } from "module"` in any of its forms.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Import {
    pub local: String,
    pub module: String,
    pub name: String,
    /// Where `local` is written.
    pub at: Location,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Renames {
    /// The imports whose local name differs from the exported one.
    pub imports: Vec<Import>,
    /// What the file exports again under another name. `local` is that name.
    pub exports: Vec<Import>,
}

/// Reads TypeScript, TSX, JavaScript and Python. Another language, and a source that
/// does not parse, has no names here.
pub fn of(grammar: Grammar, bytes: &[u8]) -> Renames {
    let python = match grammar {
        Grammar::Python => true,
        Grammar::Typescript | Grammar::Tsx | Grammar::Javascript => false,
        _ => return Renames::default(),
    };
    let Ok(source) = std::str::from_utf8(bytes) else {
        return Renames::default();
    };
    let Ok(tree) = universal::parse(grammar, bytes) else {
        return Renames::default();
    };
    let mut names = Names {
        source,
        imports: Vec::new(),
        exports: Vec::new(),
        again: Vec::new(),
    };
    // No recursion: the depth of the tree is chosen by the source.
    let mut open = vec![tree.root_node()];
    while let Some(node) = open.pop() {
        match node.kind() {
            "import_from_statement" if python => names.python_import(node),
            "import_statement" if !python => names.import(node),
            "export_statement" if !python => names.export(node),
            "variable_declarator" if !python => names.require(node),
            _ => {}
        }
        open.extend(children(node));
    }
    names.finish()
}

/// `from module import name`, on Python.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FromImport {
    /// As it is written, with the dots of a relative import.
    pub module: String,
    /// The name in the module, not the local one. None is `*`.
    pub name: Option<String>,
}

/// What a Python file imports, renamed or not.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PythonImports {
    pub names: Vec<FromImport>,
    /// The module of each `import a.b.c`, with or without an alias.
    pub modules: Vec<String>,
}

pub fn python_imports(bytes: &[u8]) -> PythonImports {
    let mut found = PythonImports::default();
    let Ok(source) = std::str::from_utf8(bytes) else {
        return found;
    };
    let Ok(tree) = universal::parse(Grammar::Python, bytes) else {
        return found;
    };
    let text = |node: Node<'_>| source.get(node.byte_range()).unwrap_or_default().to_owned();
    let mut open = vec![tree.root_node()];
    while let Some(node) = open.pop() {
        open.extend(children(node));
        if !matches!(node.kind(), "import_statement" | "import_from_statement") {
            continue;
        }
        let names: Vec<_> = node
            .children_by_field_name("name", &mut node.walk())
            .map(|part| text(part.child_by_field_name("name").unwrap_or(part)))
            .collect();
        let Some(module) = node.child_by_field_name("module_name").map(text) else {
            found.modules.extend(names);
            continue;
        };
        let star = children(node).iter().any(|c| c.kind() == "wildcard_import");
        let names = names.into_iter().map(Some).chain(star.then_some(None));
        found.names.extend(names.map(|name| FromImport {
            module: module.clone(),
            name,
        }));
    }
    found
}

struct Names<'a> {
    source: &'a str,
    imports: Vec<Import>,
    exports: Vec<Import>,
    /// `export { from as to }` without a module, and `export default from`: `from` may be
    /// an import. The last part is the new name.
    again: Vec<(&'a str, Node<'a>, &'a str)>,
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    node.named_children(&mut node.walk()).collect()
}

fn type_only(node: Node<'_>) -> bool {
    node.children(&mut node.walk()).any(|c| c.kind() == "type")
}

impl<'a> Names<'a> {
    fn text(&self, node: Node<'_>) -> &'a str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    /// An identifier, or a string without an escape.
    fn name(&self, node: Node<'_>) -> Option<&'a str> {
        let text = self.text(node);
        if node.kind() != "string" {
            return Some(text);
        }
        let inner = text.get(1..text.len().checked_sub(1)?)?;
        (!inner.contains('\\')).then_some(inner)
    }

    fn found(&self, local: Node<'_>, module: &str, name: &str) -> Import {
        let start = local.start_position();
        Import {
            // A string with an escape stays as it is written.
            local: self
                .name(local)
                .unwrap_or_else(|| self.text(local))
                .to_owned(),
            module: module.to_owned(),
            name: name.to_owned(),
            at: Location {
                offset: local.start_byte(),
                line: start.row + 1,
                column: start.column + 1,
            },
        }
    }

    /// The names of `{ name, name as alias }`, each with the node of the name it gets.
    fn specifiers(&self, list: Node<'a>) -> Vec<(&'a str, Node<'a>)> {
        children(list)
            .into_iter()
            .filter(|s| matches!(s.kind(), "import_specifier" | "export_specifier"))
            .filter(|s| !type_only(*s))
            .filter_map(|s| {
                let name = s.child_by_field_name("name")?;
                let to = s.child_by_field_name("alias").unwrap_or(name);
                Some((self.name(name)?, to))
            })
            .collect()
    }

    fn module(&self, statement: Node<'_>) -> Option<&'a str> {
        self.name(statement.child_by_field_name("source")?)
    }

    fn import(&mut self, node: Node<'a>) {
        let Some(module) = self.module(node).filter(|_| !type_only(node)) else {
            return;
        };
        for clause in children(node) {
            if clause.kind() != "import_clause" {
                continue;
            }
            for part in children(clause) {
                if part.kind() == "identifier" {
                    self.imports.push(self.found(part, module, "default"));
                } else if part.kind() == "named_imports" {
                    for (name, to) in self.specifiers(part) {
                        self.imports.push(self.found(to, module, name));
                    }
                }
            }
        }
    }

    fn export(&mut self, node: Node<'a>) {
        if type_only(node) {
            return;
        }
        if let Some(value) = node.child_by_field_name("value").map(plain)
            && value.kind() == "identifier"
        {
            self.again.push((self.text(value), value, "default"));
        }
        for clause in children(node) {
            if clause.kind() != "export_clause" {
                continue;
            }
            for (name, to) in self.specifiers(clause) {
                match self.module(node) {
                    Some(module) => self.exports.push(self.found(to, module, name)),
                    None => {
                        let new = self.name(to).unwrap_or_else(|| self.text(to));
                        self.again.push((name, to, new));
                    }
                }
            }
        }
    }

    /// `const { name: local } = require("module")` and `const local = require("module").name`,
    /// also with `await import("module")`.
    fn require(&mut self, node: Node<'a>) {
        let (Some(to), Some(value)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("value"),
        ) else {
            return;
        };
        let value = plain(value);
        if to.kind() == "identifier" && value.kind() == "member_expression" {
            let (Some(object), Some(name)) = (
                value.child_by_field_name("object"),
                value.child_by_field_name("property"),
            ) else {
                return;
            };
            if let Some(module) = self.loaded(plain(object)) {
                self.imports.push(self.found(to, module, self.text(name)));
            }
        } else if to.kind() == "object_pattern"
            && let Some(module) = self.loaded(value)
        {
            for part in children(to) {
                let (name, mut local) = match part.kind() {
                    "pair_pattern" => {
                        let (Some(key), Some(local)) = (
                            part.child_by_field_name("key"),
                            part.child_by_field_name("value"),
                        ) else {
                            continue;
                        };
                        let Some(name) = self.name(key) else {
                            continue;
                        };
                        (name, local)
                    }
                    "shorthand_property_identifier_pattern" => (self.text(part), part),
                    _ => continue,
                };
                // A default value: `{ name: local = other }`.
                if local.kind() == "assignment_pattern" {
                    let Some(left) = local.child_by_field_name("left") else {
                        continue;
                    };
                    local = left;
                }
                self.imports.push(self.found(local, module, name));
            }
        }
    }

    /// The module of `require("module")` or `import("module")`.
    fn loaded(&self, call: Node<'a>) -> Option<&'a str> {
        if call.kind() != "call_expression" {
            return None;
        }
        let callee = self.text(call.child_by_field_name("function")?);
        let first = call.child_by_field_name("arguments")?.named_child(0)?;
        (matches!(callee, "require" | "import") && first.kind() == "string")
            .then(|| self.name(first))
            .flatten()
    }

    fn python_import(&mut self, node: Node<'a>) {
        let Some(module) = node.child_by_field_name("module_name") else {
            return;
        };
        let module = self.text(module);
        for part in node.children_by_field_name("name", &mut node.walk()) {
            if part.kind() == "aliased_import"
                && let Some(name) = part.child_by_field_name("name")
                && let Some(to) = part.child_by_field_name("alias")
            {
                self.imports.push(self.found(to, module, self.text(name)));
            }
        }
    }

    fn finish(mut self) -> Renames {
        for (from, to, new) in std::mem::take(&mut self.again) {
            for import in self.imports.iter().filter(|i| i.local == from) {
                let mut export = self.found(to, &import.module, &import.name);
                export.local = new.to_owned();
                self.exports.push(export);
            }
        }
        let renamed = |i: &Import| i.local != i.name;
        self.imports.retain(renamed);
        self.exports.retain(renamed);
        // The walk goes from the end of the file to its start.
        self.imports.sort_by_key(|i| i.at.offset);
        self.exports.sort_by_key(|i| i.at.offset);
        Renames {
            imports: self.imports,
            exports: self.exports,
        }
    }
}

/// The value inside `(..)`, `await ..`, `.. as T` and `..!`.
fn plain(mut node: Node<'_>) -> Node<'_> {
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "await_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) {
        let Some(inner) = node.named_child(0) else {
            break;
        };
        node = inner;
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPTS: [Grammar; 3] = [Grammar::Typescript, Grammar::Tsx, Grammar::Javascript];

    fn read(names: &[Import]) -> Vec<String> {
        names
            .iter()
            .map(|i| format!("{} = {} of {} @{}", i.local, i.name, i.module, i.at.line))
            .collect()
    }

    #[track_caller]
    fn script(text: &str, imports: &[&str], exports: &[&str]) {
        for grammar in SCRIPTS {
            let names = of(grammar, text.as_bytes());
            assert_eq!(read(&names.imports), imports, "{grammar:?} {text}");
            assert_eq!(read(&names.exports), exports, "{grammar:?} {text}");
        }
    }

    #[test]
    fn each_form_of_a_renamed_import() {
        for text in [
            "import { a as b } from \"./m\";",
            "import x, { c, a as b } from './m';",
            "import { \"a\" as b } from \"./m\";",
            "const { a: b } = require(\"./m\");",
            "const { a: b = null, c } = require(\"./m\");",
            "const { \"a\": b } = require('./m');",
            "const b = require(\"./m\").a;",
            "let b = (require(\"./m\")).a;",
            "async function f() { const { a: b } = await import(\"./m\"); }",
            "async function f() { const b = (await import(\"./m\")).a; }",
            "function f() { if (g) { const b = require(\"./m\").a; } }",
        ] {
            let names = of(Grammar::Javascript, text.as_bytes()).imports;
            let b: Vec<_> = names.into_iter().filter(|i| i.local == "b").collect();
            assert_eq!(read(&b), ["b = a of ./m @1"], "{text}");
        }
        script("import x from \"./m\";", &["x = default of ./m @1"], &[]);
    }

    #[test]
    fn a_name_that_stays_the_same_is_not_renamed() {
        for text in [
            "import { a } from \"./m\";",
            "import * as b from \"./m\";",
            "const { a } = require(\"./m\");",
            "const a = require(\"./m\").a;",
            "const b = require(\"./m\");",
            "const b = require(name).a;",
            "const b = load(\"./m\").a;",
            "const { a: b } = m;",
            "const b = m.a;",
            "export { a } from \"./m\";",
            "export * from \"./m\";",
            "import { a } from \"./m\";\nexport { a };",
            "const a = 1;\nexport { a as b };",
        ] {
            script(text, &[], &[]);
        }
    }

    #[test]
    fn an_export_under_another_name() {
        script(
            "\nexport { a as b, c } from \"./m\";",
            &[],
            &["b = a of ./m @2"],
        );
        script(
            "export { a as default } from \"./m\";",
            &[],
            &["default = a of ./m @1"],
        );
        script(
            "import { a } from \"./m\";\nexport { a as b };",
            &[],
            &["b = a of ./m @2"],
        );
        script(
            "import { a } from \"./m\";\nexport default a;",
            &[],
            &["default = a of ./m @2"],
        );
        script("const a = 1;\nexport default a;", &[], &[]);
        script("import { a } from \"./m\";\nexport default a(1);", &[], &[]);
        // The export may stand before the import.
        script(
            "export { c };\nimport { a as c } from \"./m\";",
            &["c = a of ./m @2"],
            &["c = a of ./m @1"],
        );
    }

    #[test]
    fn types_are_no_values() {
        for text in [
            "import type { a as b } from \"./m\";",
            "import { type a as b } from \"./m\";",
            "export type { a as b } from \"./m\";",
        ] {
            for grammar in [Grammar::Typescript, Grammar::Tsx] {
                assert_eq!(
                    of(grammar, text.as_bytes()),
                    Renames::default(),
                    "{grammar:?} {text}"
                );
            }
        }
    }

    #[test]
    fn python() {
        let text = "from m.n import a as b, c\nfrom .p import (\n    d as e,\n)\nimport m as k\ndef f():\n    from q import g as h\n";
        assert_eq!(
            read(&of(Grammar::Python, text.as_bytes()).imports),
            ["b = a of m.n @1", "e = d of .p @3", "h = g of q @7"]
        );
    }

    #[test]
    fn what_a_python_file_imports() {
        let text = "from m.n import a as b, c\nfrom . import (\n    d,\n)\nfrom ..p import *\nimport q\nimport r.s as t, u.v\n";
        let mut found = python_imports(text.as_bytes());
        let mut names: Vec<_> = found
            .names
            .iter()
            .map(|i| format!("{} {}", i.module, i.name.as_deref().unwrap_or("*")))
            .collect();
        names.sort();
        assert_eq!(names, [". d", "..p *", "m.n a", "m.n c"]);
        found.modules.sort();
        assert_eq!(found.modules, ["q", "r.s", "u.v"]);
        assert_eq!(python_imports(b"\xff"), PythonImports::default());
    }

    #[test]
    fn another_language_and_a_broken_text_have_no_names() {
        assert_eq!(of(Grammar::Go, b"package m"), Renames::default());
        assert_eq!(of(Grammar::Javascript, b"\xff"), Renames::default());
    }
}
