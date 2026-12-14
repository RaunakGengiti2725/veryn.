//! psycopg "pyformat" markers (`%s`, `%%`) rewritten to PostgreSQL `$n`
//! before parsing, with a map back to the original text.
//!
//! psycopg substitutes over the whole string, without regard to SQL quoting,
//! and binds the k-th `%s` to the k-th parameter. The rewrite is exact only
//! when every `%` is outside quotes and comments, so any `%` that is not a
//! clean `%s` or `%%` outside them fails closed. Named markers (`%(name)s`)
//! take their values from a mapping and stay unsupported.

use std::ops::Range;

use sqlparser::{
    dialect::PostgreSqlDialect,
    tokenizer::{Token, Tokenizer},
};

use super::Error::{self, UnsupportedMarker, UnsupportedSql};

/// One rewritten marker: where `%s` was, and where its `$k` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerOffset {
    pub original: Range<usize>,
    pub normalized: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalized {
    /// PostgreSQL text with `$1..$n` in written order.
    pub text: String,
    /// One entry per marker, in written order; entry k-1 is `$k`.
    pub markers: Vec<MarkerOffset>,
}

/// Whether the text uses a pyformat marker at all. Text without one keeps
/// the ordinary path, so `$n` text with a `%` operator is not affected.
pub fn uses_pyformat(text: &str) -> bool {
    text.contains("%s") || text.contains("%(")
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Rewrite `%s` to `$k` and `%%` to `%`. Fails with `UnsupportedSql` for
/// mixed styles (`$`), comments, escape strings and backslashes, and with
/// `UnsupportedMarker` for any other `%` use, including one inside quotes.
pub fn normalize(text: &str) -> Result<Normalized, Error> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut markers = Vec::new();
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        match bytes[i] {
            // `$` is either a `$n` marker (mixed with `%s`) or dollar quoting.
            b'$' | b'\\' => return Err(UnsupportedSql),
            b'-' if bytes.get(i + 1) == Some(&b'-') => return Err(UnsupportedSql),
            b'/' if bytes.get(i + 1) == Some(&b'*') => return Err(UnsupportedSql),
            quote @ (b'\'' | b'"') => {
                // An E'' string takes backslash escapes; refuse the prefix.
                if quote == b'\''
                    && i > 0
                    && matches!(bytes[i - 1], b'e' | b'E')
                    && (i < 2 || !ident_byte(bytes[i - 2]))
                {
                    return Err(UnsupportedSql);
                }
                let mut j = i + 1;
                loop {
                    match bytes.get(j) {
                        None => return Err(UnsupportedSql),
                        Some(b'%') => return Err(UnsupportedMarker),
                        Some(&b) if b == quote => {
                            if bytes.get(j + 1) == Some(&quote) {
                                j += 2;
                            } else {
                                break;
                            }
                        }
                        Some(_) => j += 1,
                    }
                }
                i = j + 1;
            }
            b'%' => match bytes.get(i + 1) {
                Some(b'%') => {
                    out.push_str(&text[copied..i + 1]);
                    i += 2;
                    copied = i;
                }
                Some(b's')
                    if (i == 0 || !ident_byte(bytes[i - 1]))
                        && bytes.get(i + 2).is_none_or(|&b| !ident_byte(b)) =>
                {
                    out.push_str(&text[copied..i]);
                    let start = out.len();
                    out.push_str(&format!("${}", markers.len() + 1));
                    markers.push(MarkerOffset {
                        original: i..i + 2,
                        normalized: start..out.len(),
                    });
                    i += 2;
                    copied = i;
                }
                _ => return Err(UnsupportedMarker),
            },
            _ => i += 1,
        }
    }
    out.push_str(&text[copied..]);
    // Every inserted `$k` must be a real placeholder token, in order, and
    // there must be no other placeholder token.
    let tokens = Tokenizer::new(&PostgreSqlDialect {}, &out)
        .tokenize()
        .map_err(|_| Error::Syntax)?;
    let seen: Vec<_> = tokens
        .iter()
        .filter_map(|t| match t {
            Token::Placeholder(p) => Some(p.as_str()),
            _ => None,
        })
        .collect();
    let expected: Vec<_> = (1..=markers.len()).map(|k| format!("${k}")).collect();
    if seen != expected {
        return Err(UnsupportedSql);
    }
    Ok(Normalized { text: out, markers })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_markers_in_order_with_offsets() {
        let n = normalize("UPDATE t SET a = %s, b = b %% 7 WHERE id = %s").unwrap();
        assert_eq!(n.text, "UPDATE t SET a = $1, b = b % 7 WHERE id = $2");
        assert_eq!(n.markers[0].original, 17..19);
        assert_eq!(&n.text[n.markers[1].normalized.clone()], "$2");
        assert_eq!(n.markers[1].original, 43..45);
    }

    #[test]
    fn refuses_what_it_cannot_rewrite_exactly() {
        for (text, error) in [
            ("UPDATE t SET a = '%s' WHERE id = %s", UnsupportedMarker),
            ("UPDATE t SET a = 'x%%' WHERE id = %s", UnsupportedMarker),
            ("UPDATE \"%s\" SET a = 1 WHERE id = %s", UnsupportedMarker),
            ("UPDATE t SET a = $1 WHERE id = %s", UnsupportedSql),
            ("UPDATE t SET a = 1 WHERE id = %s -- %s", UnsupportedSql),
            ("UPDATE t SET a = 1 /* %s */ WHERE id = %s", UnsupportedSql),
            ("UPDATE t SET a = E'x' WHERE id = %s", UnsupportedSql),
            (
                "UPDATE t SET a = %(a)s WHERE id = %(id)s",
                UnsupportedMarker,
            ),
            ("UPDATE t SET a = %d WHERE id = %s", UnsupportedMarker),
            ("UPDATE t SET a = x%s WHERE id = %s", UnsupportedMarker),
            ("UPDATE t SET a = %sx WHERE id = %s", UnsupportedMarker),
            ("UPDATE t SET a = 1 WHERE id = %", UnsupportedMarker),
            ("UPDATE t SET a = %s WHERE b = 'open", UnsupportedSql),
        ] {
            assert_eq!(normalize(text), Err(error), "{text}");
        }
    }
}
