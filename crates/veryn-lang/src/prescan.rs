//! Bound recursion before entering Oxc. Count raw bytes conservatively even
//! inside literals. Only discard a path's cost after a complete declaration.
//! Unrecognized syntax keeps its cost through the rest of the file.

use veryn_core::evidence::UnknownCause;

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_DEPTH: usize = 1024;
/// Per uninterrupted path, including closers and the innermost expression.
/// Non-closing tokens separately cost one depth unit, except a terminal word.
pub const MAX_TOKENS: usize = MAX_DEPTH * 2 + 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measure {
    pub max_bracket_depth: usize,
    /// Non-closing tokens, including the optional terminal word.
    pub max_chain: usize,
    pub max_tokens: usize,
    pub rejection: Option<UnknownCause>,
}

/// High-water marks include the first rejected token. Oversize or invalid
/// UTF-8 input is skipped before measuring any tokens.
pub fn measure(bytes: &[u8]) -> Measure {
    scan(bytes).0
}

pub fn check(bytes: &[u8]) -> Result<&str, UnknownCause> {
    scan(bytes).1
}

fn scan(bytes: &[u8]) -> (Measure, Result<&str, UnknownCause>) {
    let mut stats = Measure::default();
    let result = (|| {
        if bytes.len() > MAX_BYTES {
            return Err(UnknownCause::SkippedFile);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| UnknownCause::SkippedFile)?;
        let source = text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes();
        let mut depth = 0usize;
        let mut boundaries = Boundaries::default();
        let mut tokens = 0;
        let mut chain = 0;
        let mut word_len = 0;
        for (i, &byte) in source.iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            stats.max_bracket_depth = stats.max_bracket_depth.max(depth);
            if depth > MAX_DEPTH {
                return Err(UnknownCause::DepthCap);
            }
            let word = is_word(byte);
            if !byte.is_ascii_whitespace() && (!word || word_len == 0) {
                tokens += 1;
                stats.max_tokens = stats.max_tokens.max(tokens);
                if !matches!(byte, b')' | b']' | b'}') {
                    chain += 1;
                    stats.max_chain = stats.max_chain.max(chain);
                    if chain > MAX_DEPTH + usize::from(word) {
                        return Err(UnknownCause::DepthCap);
                    }
                }
                if tokens > MAX_TOKENS {
                    return Err(UnknownCause::DepthCap);
                }
            }
            // Bound expansion of long names into qualified keys.
            word_len = if word { (word_len + 1) % 64 } else { 0 };
            if boundaries.completed(source, i) {
                tokens = 0;
                chain = 0;
            }
        }
        Ok(text)
    })();
    stats.rejection = result.as_ref().err().cloned();
    (stats, result)
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

#[derive(Default)]
enum Statement {
    #[default]
    Start,
    Declaration,
    Function,
    ReturnType,
    TypedFunction,
    Body,
}

/// Recognize only module-level siblings. Never infer a boundary from a
/// newline, a close brace in an expression, or a nested statement terminator.
/// The lexical stack is separate from the raw bracket limit above.
#[derive(Default)]
struct Boundaries {
    statement: Statement,
    closers: Vec<u8>,
    next: usize,
    previous: u8,
}

impl Boundaries {
    fn completed(&mut self, source: &[u8], i: usize) -> bool {
        if i < self.next || source[i].is_ascii_whitespace() {
            return false;
        }
        self.next = i;
        let Some(done) = self.advance(&source[i..]) else {
            // An ambiguous lexical context cannot certify later siblings.
            self.next = source.len();
            return false;
        };
        if done {
            self.statement = Statement::Start;
        }
        done
    }

    fn advance(&mut self, s: &[u8]) -> Option<bool> {
        use Statement::*;
        let b = s[0];
        // next always advances from the start of this token.
        let mut len = 1;
        match s {
            [b'/', b'/', ..] => {
                // Include both Unicode line terminators without treating
                // every multibyte punctuation mark as a line break.
                let end = s.iter().enumerate().position(|(i, &c)| {
                    matches!(c, b'\r' | b'\n') || matches!(&s[i..], [0xe2, 0x80, 0xa8 | 0xa9, ..])
                })?;
                self.next += end + if s[end] == 0xe2 { 3 } else { 1 };
                return Some(false);
            }
            [b'/', b'*', ..] => {
                self.next += s[2..].windows(2).position(|w| w == b"*/")? + 4;
                return Some(false);
            }
            _ => {}
        }
        let mut done = false;
        match b {
            b if is_word(b) => {
                len = s.iter().take_while(|&&c| is_word(c)).count();
                if matches!(self.statement, ReturnType) {
                    self.statement = TypedFunction;
                } else if matches!(self.statement, Start) {
                    self.statement = match &s[..len] {
                        b"export" | b"default" | b"async" => Start,
                        b"function" => Function,
                        b"const" | b"let" | b"var" | b"import" | b"type" => Declaration,
                        _ => return None,
                    };
                }
            }
            b';' if self.closers.is_empty() => {
                if !matches!(self.statement, Start | Declaration) {
                    return None;
                }
                done = true;
            }
            _ if matches!(self.statement, Start) => return None,
            b':' if self.closers.is_empty()
                && matches!(self.statement, Function)
                && self.previous == b')' =>
            {
                self.statement = ReturnType;
            }
            b'{' if matches!(self.statement, TypedFunction) => {
                self.statement = Body;
                self.closers.push(b'}');
            }
            _ if matches!(self.statement, ReturnType | TypedFunction) => return None,
            b'(' => self.closers.push(b')'),
            b'[' => self.closers.push(b']'),
            b'{' => {
                if self.closers.is_empty() && matches!(self.statement, Function) {
                    if self.previous != b')' {
                        return None;
                    }
                    self.statement = Body;
                }
                self.closers.push(b'}');
            }
            // A template interpolation resumes its enclosing template after
            // the matching brace. Nested expressions use the same stack.
            b'`' => len = self.template_part(s)?,
            b'}' if self.closers.last() == Some(&b'$') => {
                self.closers.pop();
                len = self.template_part(s)?;
            }
            b')' | b']' | b'}' => {
                if self.closers.pop()? != b {
                    return None;
                }
                done = self.closers.is_empty() && matches!(self.statement, Body);
            }
            b'\'' | b'"' => len = literal_len(s)?,
            // Only recognize regex literals in an unambiguous initializer.
            b'/' if self.previous == b'=' => len = literal_len(s)?,
            b'/' | b'\\' => return None,
            _ => {}
        }
        self.previous = b;
        self.next += len;
        Some(done)
    }

    fn template_part(&mut self, s: &[u8]) -> Option<usize> {
        let mut i = 1;
        while let Some(&b) = s.get(i) {
            match b {
                b'\\' => i += 1,
                b'`' => return Some(i + 1),
                b'$' if s.get(i + 1) == Some(&b'{') => {
                    self.closers.push(b'$');
                    return Some(i + 2);
                }
                _ => {}
            }
            i += 1;
        }
        None
    }
}

fn literal_len(s: &[u8]) -> Option<usize> {
    let mut class = false;
    let mut i = 1;
    while let Some(&b) = s.get(i) {
        match b {
            b'\\' => i += 1,
            b'[' if s[0] == b'/' => class = true,
            b']' if s[0] == b'/' => class = false,
            c if !class && c == s[0] => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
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
