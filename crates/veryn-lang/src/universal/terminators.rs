//! A parser that counts only LF can swallow code after a different line ending.
//! Bash (POSIX), Go and Rust end line comments at LF; Ruby treats CR as space.
//! GCC and Clang (C/C++), Java (JLS 3.4), Dart NEWLINE, Kotlin NL, Lua's
//! lexer, PHP line comments, Python universal newlines and Swift line breaks
//! recognize lone CR. ECMA-262 LineTerminator also includes LS and PS for
//! JavaScript, TypeScript and TSX. C# new-line additionally includes NEL.

use super::Grammar;

pub(super) fn unsupported(grammar: Grammar, bytes: &[u8]) -> bool {
    use Grammar::*;

    let (ls_ps, nel) = match grammar {
        Bash | Go | Ruby | Rust => return false,
        C | Cpp | Dart | Java | Kotlin | Lua | Php | Python | Swift => (false, false),
        // Fail closed on lone CR until Elixir and Scala lexer behavior is verified.
        Elixir | Scala => (false, false),
        Javascript | Typescript | Tsx => (true, false),
        Csharp => (true, true),
    };
    bytes.iter().enumerate().any(|(i, byte)| match byte {
        b'\r' => bytes.get(i + 1) != Some(&b'\n'),
        0xc2 if nel => bytes.get(i + 1) == Some(&0x85),
        0xe2 if ls_ps => matches!(bytes[i..], [0xe2, 0x80, 0xa8 | 0xa9, ..]),
        _ => false,
    })
}
