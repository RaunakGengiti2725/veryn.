use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, de::IgnoredAny};
use toml::Table as Fields;
use veryn_core::id::{RepoPath, SemanticKey};

use crate::{Contract, Kind, Review, State, Status, Target};

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("{path}: {message}")]
    Invalid { path: String, message: &'static str },
    #[error("invalid semantic key: {0}")]
    SemanticKey(&'static str),
}

fn invalid(path: impl Into<String>, message: &'static str) -> ParseError {
    ParseError::Invalid {
        path: path.into(),
        message,
    }
}

/// Parses `path::symbol#n`. The first `::` separates the path, so paths
/// containing `::` cannot be represented. Symbols may be qualified.
pub fn parse_semantic_key(text: &str) -> Result<SemanticKey, ParseError> {
    use ParseError::SemanticKey as Bad;
    let (head, n) = text.rsplit_once('#').ok_or(Bad("missing #n"))?;
    let (path, symbol) = head.split_once("::").ok_or(Bad("missing ::"))?;
    let number = n.parse::<u32>().map_err(|_| Bad("expected a u32"))?;
    if number.to_string() != n {
        return Err(Bad("noncanonical disambiguator"));
    }
    let path = RepoPath::new(path).map_err(|_| Bad("invalid repository path"))?;
    SemanticKey::new(path, symbol, number).map_err(|_| Bad("empty symbol"))
}

/// Rejects paths containing `::` or ending in `:` because the first `::`
/// must unambiguously separate the path from the qualified symbol.
pub fn format_semantic_key(key: &SemanticKey) -> Result<String, ParseError> {
    let path = key.repo_path().as_str();
    if path.contains("::") || path.ends_with(':') {
        return Err(ParseError::SemanticKey("ambiguous path separator"));
    }
    Ok(format!(
        "{path}::{}#{}",
        key.qualified_symbol(),
        key.disambiguator()
    ))
}

// Preserve unknown field names for diagnostics, including the contract index.
type Extra = BTreeMap<String, IgnoredAny>;

#[derive(Deserialize)]
struct Document {
    schema: Option<String>,
    contract: Option<Vec<Entry>>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Deserialize)]
struct Entry {
    id: Option<String>,
    kind: Option<Kind>,
    status: Option<Status>,
    statement: Option<String>,
    target: Option<Fields>,
    review: Option<Fields>,
    checked: Option<Fields>,
    invalidated: Option<Fields>,
    #[serde(flatten)]
    extra: Extra,
}

fn known<'a>(
    path: &str,
    mut keys: impl Iterator<Item = &'a String>,
    allowed: &[&str],
) -> Result<(), ParseError> {
    if let Some(key) = keys.find(|k| !allowed.contains(&k.as_str())) {
        let key = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        return Err(invalid(key, "unknown key"));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

struct Section {
    path: String,
    fields: Fields,
}

impl Section {
    fn new(path: String, fields: Fields, allowed: &[&str]) -> Result<Self, ParseError> {
        known(&path, fields.keys(), allowed)?;
        Ok(Self { path, fields })
    }

    fn text(&self, name: &str) -> Result<String, ParseError> {
        self.fields
            .get(name)
            .and_then(toml::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| invalid(format!("{}.{name}", self.path), "expected nonempty text"))
    }

    fn optional(&self, name: &str) -> Result<Option<String>, ParseError> {
        self.fields
            .contains_key(name)
            .then(|| self.text(name))
            .transpose()
    }

    fn target(self) -> Result<Target, ParseError> {
        if self.fields.is_empty() {
            return Err(invalid(self.path, "expected at least one selector"));
        }
        let function = self
            .optional("function")?
            .map(|s| parse_semantic_key(&s))
            .transpose()
            .map_err(|_| invalid(format!("{}.function", self.path), "invalid semantic key"))?;
        Ok(Target {
            action: self.optional("action")?,
            pred: self.optional("pred")?,
            callee: self.optional("callee")?,
            function,
        })
    }

    fn review(self) -> Result<Review, ParseError> {
        if let Some(rule) = self.optional("rule")? {
            if self.fields.len() != 1 {
                return Err(invalid(self.path, "expected either by and at or rule"));
            }
            if !valid_id(&rule) {
                return Err(invalid(format!("{}.rule", self.path), "invalid rule id"));
            }
            Ok(Review::Rule(rule))
        } else {
            Ok(Review::Human {
                by: self.text("by")?,
                at: self.text("at")?,
            })
        }
    }
}

impl Entry {
    fn into_contract(self, path: &str) -> Result<Contract, ParseError> {
        // Report misspelled keys before reporting the fields they replaced.
        known(path, self.extra.keys(), &[])?;
        let missing = |key| invalid(format!("{path}.{key}"), "missing field");
        let id = self.id.ok_or_else(|| missing("id"))?;
        let kind = self.kind.ok_or_else(|| missing("kind"))?;
        let status = self.status.ok_or_else(|| missing("status"))?;
        let statement = self.statement.ok_or_else(|| missing("statement"))?;
        if !valid_id(&id) {
            return Err(invalid(format!("{path}.id"), "invalid contract id"));
        }
        if statement.trim().is_empty() {
            return Err(invalid(
                format!("{path}.statement"),
                "expected nonempty text",
            ));
        }
        let section =
            |name, fields, keys: &[&str]| Section::new(format!("{path}.{name}"), fields, keys);
        let target = section(
            "target",
            self.target.ok_or_else(|| missing("target"))?,
            &["action", "pred", "callee", "function"],
        )?
        .target()?;
        let review = self
            .review
            .map(|f| section("review", f, &["by", "at", "rule"])?.review())
            .transpose()?;
        let checked = self
            .checked
            .map(|f| {
                section("checked", f, &["revision"])?
                    .text("revision")?
                    .parse()
                    .map_err(|_| invalid(format!("{path}.checked.revision"), "invalid b3 digest"))
            })
            .transpose()?;
        let invalidated = self
            .invalidated
            .map(|f| section("invalidated", f, &["reason"])?.text("reason"))
            .transpose()?;
        match status {
            Status::Candidate | Status::Reviewed | Status::Enforced if checked.is_some() => {
                return Err(invalid(
                    format!("{path}.checked"),
                    "unexpected checked revision",
                ));
            }
            Status::Candidate | Status::Reviewed | Status::Enforced | Status::CheckedAtRevision
                if invalidated.is_some() =>
            {
                return Err(invalid(
                    format!("{path}.invalidated"),
                    "unexpected invalidation",
                ));
            }
            Status::Reviewed if !matches!(review, Some(Review::Human { .. })) => {
                return Err(invalid(format!("{path}.review"), "expected a human review"));
            }
            Status::Enforced | Status::CheckedAtRevision if review.is_none() => {
                return Err(invalid(format!("{path}.review"), "missing review"));
            }
            Status::CheckedAtRevision if checked.is_none() => {
                return Err(invalid(format!("{path}.checked"), "missing revision"));
            }
            Status::Invalidated if invalidated.is_none() => {
                return Err(invalid(format!("{path}.invalidated"), "missing reason"));
            }
            _ => {}
        }
        Ok(Contract {
            id,
            kind,
            statement,
            target,
            state: State {
                status,
                review,
                checked,
                invalidated,
            },
        })
    }
}

/// Validates the document in source order. Rule approval is external to the
/// document; use [`crate::check_status`] on each returned contract.
pub fn parse(source: &str) -> Result<Vec<Contract>, ParseError> {
    let document: Document = toml::from_str(source)?;
    known("", document.extra.keys(), &[])?;
    if document.schema.as_deref() != Some("veryn.contracts/0") {
        return Err(invalid("schema", "expected veryn.contracts/0"));
    }
    let mut ids = BTreeSet::new();
    document
        .contract
        .ok_or_else(|| invalid("contract", "missing contract list"))?
        .into_iter()
        .enumerate()
        .map(|(i, entry)| {
            let contract = entry.into_contract(&format!("contract[{i}]"))?;
            if !ids.insert(contract.id.clone()) {
                return Err(invalid(
                    format!("contract[{i}].id"),
                    "duplicate contract id",
                ));
            }
            Ok(contract)
        })
        .collect()
}
