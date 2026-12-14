//! Bound recursion before entering Oxc. Charge raw bytes even inside literals.
//! At each token retain at least the cost of the open ancestor path, including
//! during recovery. Discard only completed siblings. A statement list saves
//! its enclosing cost through the opening brace. A sibling resumes there,
//! never at zero except at module scope. On ambiguity stop certifying resets.
//! In TypeScript a brace after an arrow may also be an object return type.
//! Semicolon-separated members are siblings there too. The closing brace
//! restores the full cost through the opener, including the enclosing type.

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
    measure_source(bytes, true)
}

pub fn check(bytes: &[u8]) -> Result<&str, UnknownCause> {
    check_source(bytes, true)
}

/// Measure with the same grammar as the parser. Keep JSX enabled if unknown.
pub fn measure_source(bytes: &[u8], jsx: bool) -> Measure {
    scan(bytes, jsx).0
}

/// Only non-JSX sources may treat angle brackets as ordinary punctuation.
pub fn check_source(bytes: &[u8], jsx: bool) -> Result<&str, UnknownCause> {
    scan(bytes, jsx).1
}

fn scan(bytes: &[u8], jsx: bool) -> (Measure, Result<&str, UnknownCause>) {
    let mut stats = Measure::default();
    let result = (|| {
        if bytes.len() > MAX_BYTES {
            return Err(UnknownCause::SkippedFile);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| UnknownCause::SkippedFile)?;
        let source = text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes();
        let mut depth = 0usize;
        let mut boundaries = Boundaries {
            jsx,
            ..Boundaries::default()
        };
        let mut cost = Cost::default();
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
            boundaries.before(source, i, &mut cost);
            let word = is_word(byte);
            if !byte.is_ascii_whitespace() && (!word || word_len == 0) {
                cost.tokens += 1;
                stats.max_tokens = stats.max_tokens.max(cost.tokens);
                if !matches!(byte, b')' | b']' | b'}') {
                    cost.chain += 1;
                    stats.max_chain = stats.max_chain.max(cost.chain);
                    if cost.chain > MAX_DEPTH + usize::from(word) {
                        return Err(UnknownCause::DepthCap);
                    }
                }
                if cost.tokens > MAX_TOKENS {
                    return Err(UnknownCause::DepthCap);
                }
            }
            // Bound expansion of long names into qualified keys.
            word_len = if word { (word_len + 1) % 64 } else { 0 };
        }
        Ok(text)
    })();
    stats.rejection = result.as_ref().err().cloned();
    (stats, result)
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

#[derive(Default, Clone, Copy)]
struct Cost {
    tokens: usize,
    chain: usize,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Position {
    #[default]
    Start,
    Prefix,
    Function,
    Name,
    Parameters,
    Control,
    Block,
    Else,
    AfterBlock,
    Other,
}

#[derive(Default)]
struct List {
    baseline: Cost,
    position: Position,
    suspended: bool,
    // A type alias or annotation may introduce a function *type* whose
    // arrow is followed by an object type, not a statement list.
    possible_type: bool,
}

enum Frame {
    Group(u8, Position),
    Block(List, bool),
    Template,
}

#[derive(Default)]
enum Slash {
    #[default]
    Ambiguous,
    Regex,
    Division,
}

impl Slash {
    fn after(token: &[u8], previous: u8) -> Self {
        match token {
            b"]" => Self::Division,
            b"return" | b"typeof" | b"instanceof" | b"in" | b"of" | b"new" | b"delete"
            | b"void" | b"throw" | b"case" | b"do" | b"else" | b"yield" | b"await"
                if previous != b'.' =>
            {
                Self::Regex
            }
            b"break" | b"catch" | b"class" | b"const" | b"continue" | b"debugger" | b"default"
            | b"enum" | b"export" | b"extends" | b"finally" | b"for" | b"function" | b"if"
            | b"import" | b"let" | b"super" | b"switch" | b"try" | b"var" | b"while" | b"with" => {
                Self::Ambiguous
            }
            _ if is_word(token[0]) => Self::Division,
            _ => Self::Ambiguous,
        }
    }
}

/// Independent of raw depth, which counts even delimiters inside literals.
/// A list is active only when no expression delimiter intervenes.
#[derive(Default)]
struct Boundaries {
    stack: Vec<Frame>,
    list: List,
    next: usize,
    previous: u8,
    jsx: bool,
    slash: Slash,
    pending: bool,
    templates: usize,
}

impl Boundaries {
    fn at_list(&self) -> bool {
        matches!(self.stack.last(), None | Some(Frame::Block(..)))
    }

    fn before(&mut self, source: &[u8], i: usize, cost: &mut Cost) {
        if i < self.next || source[i].is_ascii_whitespace() {
            return;
        }
        self.next = i;
        if self.advance(&source[i..], cost).is_none() {
            // Keep counting through the rest of the file on lexical uncertainty.
            self.next = source.len();
        }
    }

    fn advance(&mut self, s: &[u8], cost: &mut Cost) -> Option<()> {
        use Position::*;
        let b = s[0];
        match s {
            [b'/', b'/', ..] => {
                let end = s.iter().enumerate().position(|(i, &c)| {
                    matches!(c, b'\r' | b'\n') || matches!(&s[i..], [0xe2, 0x80, 0xa8 | 0xa9, ..])
                })?;
                self.next += end + if s[end] == 0xe2 { 3 } else { 1 };
                return Some(());
            }
            [b'/', b'*', ..] => {
                self.next += s[2..].windows(2).position(|w| w == b"*/")? + 4;
                return Some(());
            }
            _ => {}
        }
        if !b.is_ascii() || (self.jsx && b == b'<') || b == b'\\' {
            return None;
        }
        let mut len = s.iter().take_while(|&&c| is_word(c)).count().max(1);
        let token = &s[..len];
        let at_list = self.at_list();
        // Delay the reset through comments and trivia. An unbraced body
        // can end in a semicolon while its parent is still open.
        if std::mem::take(&mut self.pending)
            && !matches!(token, b"else" | b"while" | b"catch" | b"finally")
        {
            *cost = self.list.baseline;
            self.list.position = Start;
            self.list.possible_type = false;
        }
        let pos = self.list.position;
        if token == b"type" || (b == b':' && pos != Parameters) {
            self.list.possible_type = true;
        }
        self.list.position = match token {
            b"export" | b"default" | b"async" if matches!(pos, Start | Prefix) => Prefix,
            b"function" if matches!(pos, Start | Prefix) => Function,
            _ if pos == Function && is_word(b) => Name,
            b"return" | b"throw" if at_list => {
                self.list.suspended = true;
                Other
            }
            b"const" | b"let" | b"class" if pos == Else => {
                self.list.suspended = true;
                Other
            }
            b"if" | b"for" | b"while" | b"catch"
                if at_list && matches!(pos, Start | Else | Block | AfterBlock) =>
            {
                Control
            }
            b"else" if at_list && self.previous != b'.' => Else,
            b"do" | b"try" | b"finally"
                if at_list && matches!(pos, Start | Else | Block | AfterBlock) =>
            {
                Block
            }
            _ => Other,
        };
        match b {
            b';' if at_list => self.pending = !self.list.suspended,
            b':' if pos == Parameters => {
                len = return_type(s)?;
                self.list.position = Parameters;
            }
            b'(' | b'[' => {
                let after = match (b, pos) {
                    (b'(', Name | Function) => Parameters,
                    (b'(', Control) => Block,
                    _ => Other,
                };
                self.stack
                    .push(Frame::Group(if b == b'(' { b')' } else { b']' }, after));
            }
            b'=' if s.starts_with(b"=>") => {
                len = 2;
                if !self.jsx || !self.list.possible_type {
                    self.list.position = Block;
                }
            }
            b'{' if self.templates == 0 && matches!(pos, Start | Block | Else | Parameters) => {
                // The opening brace itself is charged by scan after this step.
                let outer = std::mem::replace(
                    &mut self.list,
                    List {
                        baseline: Cost {
                            tokens: cost.tokens + 1,
                            chain: cost.chain + 1,
                        },
                        ..List::default()
                    },
                );
                self.stack.push(Frame::Block(outer, pos == Parameters));
            }
            b'{' => self.stack.push(Frame::Group(b'}', Other)),
            b'`' => len = self.template_part(s)?,
            b')' | b']' | b'}' => match self.stack.pop()? {
                Frame::Template if b == b'}' => {
                    self.templates -= 1;
                    len = self.template_part(s)?;
                }
                Frame::Group(end, after) if b == end => self.list.position = after,
                Frame::Block(outer, declaration) if b == b'}' => {
                    *cost = self.list.baseline;
                    self.list = outer;
                    self.list.position = AfterBlock;
                    self.pending = declaration && self.stack.is_empty() && !self.list.suspended;
                }
                _ => return None,
            },
            b'\'' | b'"' => len = literal_len(s)?,
            b'/' if self.previous == b'=' || (!self.jsx && matches!(self.slash, Slash::Regex)) => {
                len = literal_len(s)?
            }
            b'/' if !self.jsx && matches!(self.slash, Slash::Division) => (),
            b'/' => return None,
            _ => {}
        }
        self.slash = Slash::after(token, self.previous);
        self.previous = s[len - 1];
        self.next += len;
        Some(())
    }

    fn template_part(&mut self, s: &[u8]) -> Option<usize> {
        let mut i = 1;
        while let Some(&b) = s.get(i) {
            match b {
                b'\\' => i += 1,
                b'`' => return Some(i + 1),
                b'$' if s.get(i + 1) == Some(&b'{') => {
                    self.stack.push(Frame::Template);
                    self.templates += 1;
                    return Some(i + 2);
                }
                _ => {}
            }
            i += 1;
        }
        None
    }
}

/// Recognize only a qualified name, optional generic arguments and one array
/// suffix. Leave the body opener to the main loop. Raw charging never skips
/// the header, including the type argument punctuation.
fn return_type(s: &[u8]) -> Option<usize> {
    let mut i = 1;
    let skip = |i: &mut usize| {
        while s.get(*i).is_some_and(u8::is_ascii_whitespace) {
            *i += 1;
        }
    };
    loop {
        skip(&mut i);
        if !is_word(*s.get(i)?) || s[i].is_ascii_digit() {
            return None;
        }
        while s.get(i).is_some_and(|&b| is_word(b)) {
            i += 1;
        }
        skip(&mut i);
        if s.get(i) != Some(&b'.') {
            break;
        }
        i += 1;
    }
    if s.get(i) == Some(&b'<') {
        let mut depth = 0;
        loop {
            match *s.get(i)? {
                b'<' => depth += 1,
                b'>' => depth -= 1,
                b'.' | b',' | b'|' | b'&' | b'[' | b']' => (),
                b if is_word(b) || b.is_ascii_whitespace() => (),
                _ => return None,
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
        skip(&mut i);
    }
    if s[i..].starts_with(b"[]") {
        i += 2;
        skip(&mut i);
    }
    (s.get(i) == Some(&b'{')).then_some(i)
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
