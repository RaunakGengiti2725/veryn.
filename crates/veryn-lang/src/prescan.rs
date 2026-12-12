//! Conservative byte bounds before entering the recursive parser. Delimiters in
//! comments and literals count too. The total also bounds unbracketed recursion
//! (prefix operators, conditional expressions, chains and nested type arguments).
//! This can reject shallow files too. For example, 256 flat declarations
//! of the form `const v0 = 0;` exceed the non-closing budget. Revisit with
//! corpus measurements before tuning the stack protection.

use veryn_core::evidence::UnknownCause;

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_DEPTH: usize = 1024;
// One token per opening delimiter plus the innermost expression. Closing
// delimiters consume no recursion budget, but still count toward total work.
pub const MAX_TOKENS: usize = MAX_DEPTH * 2 + 1;

pub fn check(bytes: &[u8]) -> Result<&str, UnknownCause> {
    if bytes.len() > MAX_BYTES {
        return Err(UnknownCause::SkippedFile);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| UnknownCause::SkippedFile)?;
    let mut depth = 0usize;
    let mut tokens = 0;
    let mut word_len = 0;
    let mut recursion = 0;
    for byte in text.strip_prefix('\u{feff}').unwrap_or(text).bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        let word = byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$');
        // Charge long names in chunks to bound expansion into qualified keys.
        if !byte.is_ascii_whitespace() && (!word || word_len == 0) {
            tokens += 1;
            if !matches!(byte, b')' | b']' | b'}') {
                recursion += 1;
                if recursion > MAX_DEPTH + usize::from(word) {
                    return Err(UnknownCause::DepthCap);
                }
            }
        }
        word_len = if word { (word_len + 1) % 64 } else { 0 };
        if depth > MAX_DEPTH || tokens > MAX_TOKENS {
            return Err(UnknownCause::DepthCap);
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_limit_includes_unbracketed_recursion() {
        assert_eq!(
            check(&vec![b'!'; MAX_TOKENS + 1]),
            Err(UnknownCause::DepthCap)
        );
        assert_eq!(check(&vec![b'!'; 1025]), Err(UnknownCause::DepthCap));
        assert_eq!(
            check(&vec![b'('; MAX_DEPTH + 1]),
            Err(UnknownCause::DepthCap)
        );
        assert!(check(&vec![b' '; MAX_BYTES]).is_ok());
        assert_eq!(
            check(&vec![b' '; MAX_BYTES + 1]),
            Err(UnknownCause::SkippedFile)
        );
    }
}
