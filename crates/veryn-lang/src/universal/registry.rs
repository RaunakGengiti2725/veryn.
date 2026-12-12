use veryn_core::id::RepoPath;

pub const PARSER_VERSION: &str = "0.27.2";

macro_rules! grammars {
    ($($grammar:ident => ($id:literal, $version:literal, $language:path, [$($ext:literal),+])),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
        pub enum Grammar { $($grammar),+ }

        pub const REGISTRY: &[Grammar] = &[$(Grammar::$grammar),+];

        impl Grammar {
            pub const fn id(self) -> &'static str {
                match self { $(Self::$grammar => $id),+ }
            }

            pub const fn version(self) -> &'static str {
                match self { $(Self::$grammar => $version),+ }
            }

            pub const fn extensions(self) -> &'static [&'static str] {
                match self { $(Self::$grammar => &[$($ext),+]),+ }
            }

            pub(crate) fn language(self) -> tree_sitter::Language {
                match self { $(Self::$grammar => $language.into()),+ }
            }
        }
    };
}

grammars! {
    Bash => ("bash", "0.25.1", tree_sitter_bash::LANGUAGE, ["sh", "bash"]),
    C => ("c", "0.24.2", tree_sitter_c::LANGUAGE, ["c", "h"]),
    Cpp => ("cpp", "0.23.4", tree_sitter_cpp::LANGUAGE, ["cc", "cpp", "cxx", "hh", "hpp", "hxx"]),
    Csharp => ("csharp", "0.24.0", tree_sitter_c_sharp::LANGUAGE, ["cs"]),
    Dart => ("dart", "0.3.0", tree_sitter_dart::LANGUAGE, ["dart"]),
    Elixir => ("elixir", "0.3.5", tree_sitter_elixir::LANGUAGE, ["ex", "exs"]),
    Go => ("go", "0.25.0", tree_sitter_go::LANGUAGE, ["go"]),
    Java => ("java", "0.23.5", tree_sitter_java::LANGUAGE, ["java"]),
    Javascript => ("javascript", "0.25.0", tree_sitter_javascript::LANGUAGE, ["js", "jsx", "mjs", "cjs"]),
    Kotlin => ("kotlin", "1.1.0", tree_sitter_kotlin_ng::LANGUAGE, ["kt", "kts"]),
    Lua => ("lua", "0.5.0", tree_sitter_lua::LANGUAGE, ["lua"]),
    Php => ("php", "0.25.2", tree_sitter_php::LANGUAGE_PHP, ["php", "phtml"]),
    Python => ("python", "0.25.0", tree_sitter_python::LANGUAGE, ["py", "pyi"]),
    Ruby => ("ruby", "0.23.1", tree_sitter_ruby::LANGUAGE, ["rb"]),
    Rust => ("rust", "0.24.2", tree_sitter_rust::LANGUAGE, ["rs"]),
    Scala => ("scala", "0.26.14", tree_sitter_scala::LANGUAGE, ["scala", "sc"]),
    Swift => ("swift", "0.7.4", tree_sitter_swift::LANGUAGE, ["swift"]),
    Tsx => ("tsx", "0.23.2", tree_sitter_typescript::LANGUAGE_TSX, ["tsx"]),
    Typescript => ("typescript", "0.23.2", tree_sitter_typescript::LANGUAGE_TYPESCRIPT, ["ts", "mts", "cts"]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    Grammar(Grammar),
    Declaration,
    /// Original final suffix without its dot. None for extensionless files.
    Unsupported(Option<String>),
}

pub fn classify(path: &RepoPath) -> SourceKind {
    let name = path.as_str().rsplit('/').next().unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|s| lower.ends_with(s))
    {
        return SourceKind::Declaration;
    }
    let Some((_, suffix)) = name.rsplit_once('.') else {
        return SourceKind::Unsupported(None);
    };
    if matches!(suffix, "C" | "H") {
        return SourceKind::Grammar(Grammar::Cpp);
    }
    REGISTRY
        .iter()
        .copied()
        .find(|g| {
            g.extensions()
                .iter()
                .any(|ext| ext.eq_ignore_ascii_case(suffix))
        })
        .map_or_else(
            || SourceKind::Unsupported(Some(suffix.to_owned())),
            SourceKind::Grammar,
        )
}
