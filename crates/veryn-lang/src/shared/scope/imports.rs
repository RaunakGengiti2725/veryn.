//! Static import forms have no baseline mapping rule. Inspect only the
//! retained production edges. Reject unfamiliar children, including
//! wildcards and escaped specifiers, without guessing local names.
use super::{Import, Origin, resolve::Tree};
use std::sync::Arc;

type Bindings = Vec<(usize, Origin)>;

impl Tree<'_> {
    fn parts(&self, i: usize) -> Vec<usize> {
        self.children[i]
            .iter()
            .copied()
            .filter(|&j| {
                !matches!(
                    self.syntax(j),
                    "comment" | "," | ";" | "(" | ")" | "{" | "}"
                )
            })
            .collect()
    }

    pub(super) fn imports(&mut self, i: usize) -> Option<Bindings> {
        if self.python {
            return self.python_imports(i);
        }
        let parts = self.parts(i);
        let (keyword, clause, from, source, erased) = match *parts.as_slice() {
            [k, c, f, s] => (k, c, f, s, false),
            [k, t, c, f, s] if self.syntax(t) == "type" => (k, c, f, s, true),
            _ => return None,
        };
        if (
            self.syntax(keyword),
            self.syntax(clause),
            self.syntax(from),
            self.syntax(source),
        ) != ("import", "import_clause", "from", "string")
        {
            return None;
        }
        let raw = self.text(source);
        if raw.len() < 2 || raw.contains('\\') {
            return None;
        }
        if erased {
            return Some(vec![]);
        }
        let module = self.copy(&raw[1..raw.len() - 1])?;
        let mut result = vec![];
        let origin = |item| Origin::Import {
            module: module.clone(),
            item,
        };
        for j in self.parts(clause) {
            match self.syntax(j) {
                "identifier" => result.push((j, origin(Import::Default))),
                "namespace_import" => {
                    let p = self.parts(j);
                    let &[star, alias, local] = p.as_slice() else {
                        return None;
                    };
                    if self.syntax(star) != "*" || self.syntax(alias) != "as" {
                        return None;
                    }
                    self.name(local)?;
                    result.push((local, origin(Import::Namespace)));
                }
                "named_imports" => {
                    for spec in self.parts(j) {
                        if self.syntax(spec) != "import_specifier" {
                            return None;
                        }
                        let p = self.parts(spec);
                        let (original, local) = match *p.as_slice() {
                            [t, id]
                                if self.syntax(t) == "type" && self.syntax(id) == "identifier" =>
                            {
                                continue;
                            }
                            [t, id, a, l]
                                if self.syntax(t) == "type"
                                    && self.syntax(id) == "identifier"
                                    && self.syntax(a) == "as"
                                    && self.syntax(l) == "identifier" =>
                            {
                                continue;
                            }
                            [id] => (id, id),
                            [id, a, l] if self.syntax(a) == "as" => (id, l),
                            _ => return None,
                        };
                        self.name(local)?;
                        result.push((local, origin(Import::Named(self.name(original)?))));
                    }
                }
                _ => return None,
            }
        }
        Some(result)
    }

    fn dotted(&mut self, i: usize) -> Option<Arc<str>> {
        if self.syntax(i) != "dotted_name" {
            return None;
        }
        let s = self.text(i);
        if !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
        {
            return None;
        }
        self.copy(s)
    }

    fn python_imports(&mut self, i: usize) -> Option<Bindings> {
        let parts = self.parts(i);
        let (from, items) = match parts.as_slice() {
            [f, m, k, items @ ..] if self.syntax(*f) == "from" && self.syntax(*k) == "import" => {
                (Some(self.dotted(*m)?), items)
            }
            [k, items @ ..] if self.syntax(*k) == "import" => (None, items),
            _ => return None,
        };
        let mut result = vec![];
        for &j in items {
            let (path, alias) = match self.syntax(j) {
                "dotted_name" => (j, None),
                "aliased_import" => {
                    let p = self.parts(j);
                    let &[path, a, local] = p.as_slice() else {
                        return None;
                    };
                    if self.syntax(a) != "as" {
                        return None;
                    }
                    (path, Some(local))
                }
                _ => return None,
            };
            let first = *self.parts(path).first()?;
            let local = alias.unwrap_or(first);
            self.name(local)?;
            let (module, item) = if let Some(module) = &from {
                if self.syntax(path) != "dotted_name" || self.parts(path).len() != 1 {
                    return None;
                }
                (module.clone(), Import::Named(self.name(first)?))
            } else {
                // import a.b binds a, import a.b as c binds a.b.
                let module = if alias.is_some() {
                    self.dotted(path)?
                } else {
                    self.name(first)?
                };
                (module, Import::Namespace)
            };
            result.push((local, Origin::Import { module, item }));
        }
        Some(result)
    }
}
