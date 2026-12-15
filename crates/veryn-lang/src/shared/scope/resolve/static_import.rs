//! Java single-member static imports.
//!
//! An explicit `import static p.q.T.m;` names every static member `m` of
//! `p.q.T`. A bare call `m(args)` selects that import only when no member
//! named `m` of an enclosing class is in scope (JLS 6.4.1, 15.12.1). This
//! module admits the one shape where the class contributes no such member
//! for certain: the call sits directly in a static method of a top-level
//! class with no supertypes, no type parameters and no member spelled `m`.
//! Everything else keeps the ordinary capture and invalidation rules.

use super::{Gap, Reach, Reason, Tree};
use crate::shared::{Kind, Role};

/// Methods every class inherits from `java.lang.Object`.
const OBJECT_METHODS: &[&str] = &[
    "equals",
    "hashCode",
    "toString",
    "getClass",
    "clone",
    "finalize",
    "notify",
    "notifyAll",
    "wait",
];

/// Constructs that open another method context or another class between
/// the call and its method.
const BARRIERS: &[&str] = &[
    "lambda_expression",
    "class_body",
    "class_declaration",
    "object_creation_expression",
    "interface_declaration",
    "enum_declaration",
    "record_declaration",
    "annotation_type_declaration",
    "constructor_declaration",
    "compact_constructor_declaration",
    "static_initializer",
    "field_declaration",
    "switch_expression",
];

/// An ASCII Java identifier without escapes.
pub(super) fn plain(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'$')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

impl Tree<'_> {
    /// Whether the callee name `reference` is a receiverless call admitted
    /// to bind the single static import whose member name is `import`.
    pub(super) fn java_static_import(&self, reference: usize, import: usize) -> bool {
        let name = self.text(reference);
        if !plain(name)
            || OBJECT_METHODS.contains(&name)
            || self.text(import) != name
            || self
                .ops
                .iter()
                .any(|o| o.syntax == "ERROR" || o.span.is_empty())
        {
            return false;
        }
        let Some(directive) = self.static_directive(import) else {
            return false;
        };
        // No other import may supply or collide with the same simple name,
        // and no static on-demand import may compete with it.
        for &j in &self.children[0] {
            if j == directive || self.syntax(j) != "import_declaration" {
                continue;
            }
            let parts = &self.children[j];
            if parts.iter().any(|&k| self.syntax(k) == "asterisk") {
                if parts.iter().any(|&k| self.syntax(k) == "static") {
                    return false;
                }
                continue;
            }
            let Some(&q) = parts
                .iter()
                .find(|&&k| matches!(self.syntax(k), "scoped_identifier" | "identifier"))
            else {
                return false;
            };
            let last = if self.syntax(q) == "identifier" {
                Some(q)
            } else {
                self.children[q].last().copied()
            };
            if last.is_none_or(|k| self.text(k) == name) {
                return false;
            }
        }
        // A bare callee: no receiver, no dot, no type arguments.
        if self.ops[reference].role != Role::Callee
            || self.ops[reference].kind != Kind::Name
            || self.syntax(reference) != "identifier"
        {
            return false;
        }
        let Some(call) = self.ops[reference].parent else {
            return false;
        };
        if self.syntax(call) != "method_invocation"
            || !matches!(self.children[call].as_slice(), &[c, a]
                if c == reference && self.syntax(a) == "argument_list")
        {
            return false;
        }
        let Some(method) = self.java_method(call) else {
            return false;
        };
        let Some(class) = self.java_host(method) else {
            return false;
        };
        if !self.java_members_avoid(class, name) {
            return false;
        }
        // No local, parameter or other use of the spelling in the method:
        // every identifier spelled `name` is itself a bare call.
        let span = self.ops[method].span.clone();
        (method + 1..self.ops.len())
            .take_while(|&k| self.ops[k].span.start < span.end)
            .filter(|&k| self.syntax(k) == "identifier" && self.text(k) == name)
            .all(|k| {
                self.ops[k].role == Role::Callee
                    && self.ops[k].parent.is_some_and(|p| {
                        self.syntax(p) == "method_invocation"
                            && matches!(self.children[p].as_slice(), &[c, a]
                                if c == k && self.syntax(a) == "argument_list")
                    })
            })
    }

    /// The top-level `import static Q.m;` that declares `import`.
    fn static_directive(&self, import: usize) -> Option<usize> {
        let q = self.ops[import].parent?;
        let directive = self.ops[q].parent?;
        if self.syntax(q) != "scoped_identifier"
            || self.children[q].last() != Some(&import)
            || self.syntax(directive) != "import_declaration"
            || self.ops[directive].parent != Some(0)
            || self.text(directive).contains('\\')
        {
            return None;
        }
        let kinds: Vec<&str> = self.children[directive]
            .iter()
            .map(|&k| self.syntax(k))
            .collect();
        if kinds != ["import", "static", "scoped_identifier", ";"] {
            return None;
        }
        // Every qualifier step is a plain identifier joined by dots.
        let mut step = q;
        loop {
            match self.children[step].as_slice() {
                &[left, dot, right]
                    if self.syntax(dot) == "."
                        && self.syntax(right) == "identifier"
                        && plain(self.text(right)) =>
                {
                    match self.syntax(left) {
                        "scoped_identifier" => step = left,
                        "identifier" if plain(self.text(left)) => return Some(directive),
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
    }

    /// The static method whose body directly holds `call`.
    fn java_method(&self, call: usize) -> Option<usize> {
        let mut current = self.ops[call].parent;
        while let Some(j) = current {
            if self.syntax(j) == "method_declaration" {
                let modifiers = self.children[j]
                    .iter()
                    .find(|&&k| self.syntax(k) == "modifiers")?;
                return self.children[*modifiers]
                    .iter()
                    .any(|&k| self.syntax(k) == "static")
                    .then_some(j);
            }
            if BARRIERS.contains(&self.syntax(j)) || self.ops[j].kind == Kind::Function {
                return None;
            }
            current = self.ops[j].parent;
        }
        None
    }

    /// The top-level class without supertypes or type parameters that
    /// declares `method` directly.
    fn java_host(&self, method: usize) -> Option<usize> {
        let body = self.ops[method].parent?;
        let class = self.ops[body].parent?;
        (self.syntax(body) == "class_body"
            && self.syntax(class) == "class_declaration"
            && self.ops[class].parent == Some(0)
            && self.children[class].iter().all(|&k| {
                matches!(
                    self.syntax(k),
                    "modifiers" | "class" | "identifier" | "class_body"
                )
            }))
        .then_some(body)
    }

    /// Every member header of the class body is recognized and none of
    /// them declares a method or field spelled `name`.
    fn java_members_avoid(&self, body: usize, name: &str) -> bool {
        self.children[body].iter().all(|&m| match self.syntax(m) {
            "{" | "}" | ";" | "line_comment" | "block_comment" | "constructor_declaration" => true,
            "method_declaration" => {
                let names: Vec<usize> = self.children[m]
                    .iter()
                    .copied()
                    .filter(|&k| self.syntax(k) == "identifier")
                    .collect();
                matches!(names.as_slice(), &[k] if self.text(k) != name)
            }
            "field_declaration" => {
                let declarators: Vec<usize> = self.children[m]
                    .iter()
                    .copied()
                    .filter(|&k| self.syntax(k) == "variable_declarator")
                    .collect();
                !declarators.is_empty()
                    && declarators.iter().all(|&d| {
                        self.children[d].first().is_some_and(|&k| {
                            self.syntax(k) == "identifier" && self.text(k) != name
                        })
                    })
            }
            _ => false,
        })
    }

    /// Whether every file-wide gap lies strictly inside the body block of a
    /// method or constructor declared directly by a top-level class. Such a
    /// body cannot declare or rebind a method name visible from another
    /// method (JLS 6.3, 6.4: local declarations are block scoped, and
    /// methods and variables are separate namespaces), and a bare call is
    /// resolved from enclosing class members and imports only (JLS 15.12.1).
    /// Gaps anywhere else, member headers included, keep the file gapped.
    pub(super) fn java_isolated(&self, gaps: &[Gap]) -> bool {
        gaps.iter().filter(|g| g.reach == Reach::File).all(|g| {
            let Some(i) = g.operation else {
                return false;
            };
            if g.reason != Reason::Unsupported {
                return false;
            }
            // Local classes and their members inside the body stay inside it.
            let mut child = i;
            let mut current = self.ops[i].parent;
            while let Some(j) = current {
                let member = matches!(
                    self.syntax(j),
                    "method_declaration" | "constructor_declaration"
                ) && self.ops[j].parent.is_some_and(|b| {
                    self.syntax(b) == "class_body"
                        && self.ops[b].parent.is_some_and(|c| {
                            self.syntax(c) == "class_declaration" && self.ops[c].parent == Some(0)
                        })
                });
                if member {
                    return child != i
                        && self.syntax(child) == "block"
                        && self.ops[child].role == Role::Body;
                }
                child = j;
                current = self.ops[j].parent;
            }
            false
        })
    }
}
