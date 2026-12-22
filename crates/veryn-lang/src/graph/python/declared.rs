//! Packages from outside that the manifests of a Python project declare.

use super::{super::manifest::Manifest, parent};
use std::collections::{BTreeMap, BTreeSet};

/// Import names that differ from the name of their package.
const RENAMED: &[(&str, &str)] = &[
    ("attr", "attrs"),
    ("bs4", "beautifulsoup4"),
    ("cv2", "opencv_python"),
    ("dateutil", "python_dateutil"),
    ("dotenv", "python_dotenv"),
    ("fitz", "pymupdf"),
    ("git", "gitpython"),
    ("jose", "python_jose"),
    ("jwt", "pyjwt"),
    ("magic", "python_magic"),
    ("multipart", "python_multipart"),
    ("mysqldb", "mysqlclient"),
    ("openssl", "pyopenssl"),
    ("pil", "pillow"),
    ("psycopg2", "psycopg2_binary"),
    ("rest_framework", "djangorestframework"),
    ("serial", "pyserial"),
    ("skimage", "scikit_image"),
    ("sklearn", "scikit_learn"),
    ("yaml", "pyyaml"),
];

/// Declared packages by the folder of the manifest.
#[derive(Debug, Default)]
pub(super) struct Declared(BTreeMap<String, BTreeSet<String>>);

/// Whether a file declares packages in a form that is read here.
pub(super) fn manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    matches!(name, "pyproject.toml" | "Pipfile") || requirements(path)
}

fn requirements(path: &str) -> bool {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let listed = dir.rsplit('/').next() == Some("requirements");
    name.ends_with(".txt") && (name.starts_with("requirements") || listed)
}

fn normal(name: &str) -> String {
    name.to_ascii_lowercase().replace(['-', '.'], "_")
}

/// The name in front of a requirement such as `fastapi[standard]>=0.1`.
fn required(text: &str) -> Option<String> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(text.len());
    // `git+https://..` and paths name no package.
    let rest = text[end..].trim_start();
    let plain = rest.is_empty()
        || rest.starts_with(['[', '=', '<', '>', '!', '~', ';', '@', '#', '(', ',']);
    (end > 0 && plain && !text.starts_with(['.', '-'])).then(|| normal(&text[..end]))
}

/// The quoted texts of a value.
fn quoted(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = value;
    while let Some(at) = rest.find(['"', '\'']) {
        let quote = &rest[at..=at];
        let Some(end) = rest[at + 1..].find(quote) else {
            break;
        };
        out.push(&rest[at + 1..at + 1 + end]);
        rest = &rest[at + end + 2..];
    }
    out
}

impl Declared {
    pub fn new<'a>(manifests: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut out = Self::default();
        for (path, source) in manifests {
            let mut names = BTreeSet::new();
            let mut dir = parent(path);
            if requirements(path) {
                names.extend(source.lines().filter_map(required));
                if dir.rsplit('/').next() == Some("requirements") {
                    dir = parent(dir);
                }
            } else {
                for (section, key, value) in Manifest::read(source).entries {
                    let table = matches!(section.as_str(), "packages" | "dev-packages")
                        || section.starts_with("tool.poetry.") && section.ends_with("dependencies");
                    let list = section == "project" && key == "dependencies"
                        || matches!(
                            section.as_str(),
                            "project.optional-dependencies" | "dependency-groups"
                        )
                        || section == "tool.uv" && key == "dev-dependencies";
                    if table {
                        names.insert(normal(&key));
                    } else if list {
                        names.extend(quoted(&value).into_iter().filter_map(required));
                    }
                }
            }
            out.0.entry(dir.to_owned()).or_default().extend(names);
        }
        out
    }

    /// Whether a manifest in a folder around the importer declares this name.
    pub fn has(&self, importer: &str, first: &str) -> bool {
        let first = normal(first);
        let other = RENAMED.iter().find(|(name, _)| *name == first);
        let mut dir = parent(importer);
        loop {
            if self.0.get(dir).is_some_and(|names| {
                names.contains(&first) || other.is_some_and(|(_, package)| names.contains(*package))
            }) {
                return true;
            }
            if dir.is_empty() {
                return false;
            }
            dir = parent(dir);
        }
    }
}
