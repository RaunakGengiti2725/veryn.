//! Bound recursion before entering Oxc. Charge raw bytes even inside literals.
//! At each token retain at least the cost of the open ancestor path, including
//! during recovery. Discard only completed siblings. A statement list saves
//! its enclosing cost through the opening brace. A sibling resumes there,
//! never at zero except at module scope. On ambiguity stop certifying resets.
//! In TypeScript a brace after an arrow may also be an object return type.
//! Semicolon-separated members are siblings there too. The closing brace
//! restores the full cost through the opener, including the enclosing type.
//! A regex after `)` can start a statement after a control head, including
//! `for await` and `do ... while`. Outside such heads a slash after a call
//! or grouped expression is division or a syntax error.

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
    scan(bytes, jsx, MAX_DEPTH).0
}

/// Only non-JSX sources may treat angle brackets as ordinary punctuation.
pub fn check_source(bytes: &[u8], jsx: bool) -> Result<&str, UnknownCause> {
    scan(bytes, jsx, MAX_DEPTH).1
}

/// Like [`check_source`] with another limit for the chain of one path. The caller has to
/// parse on a stack that is large enough for it. Brackets keep [`MAX_DEPTH`].
pub(crate) fn check_chain(bytes: &[u8], jsx: bool, chain: usize) -> Result<&str, UnknownCause> {
    scan(bytes, jsx, chain).1
}

fn scan(bytes: &[u8], jsx: bool, chain: usize) -> (Measure, Result<&str, UnknownCause>) {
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
                    if cost.chain > chain + usize::from(word) {
                        return Err(UnknownCause::DepthCap);
                    }
                }
                if cost.tokens > chain * 2 + 1 {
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
    Body(BodyKind),
    Member,
    Control,
    Block,
    Else,
    AfterBlock,
    Other,
}

#[derive(Clone, Copy, PartialEq)]
enum BodyKind {
    Plain,
    Declaration,
    Class(bool),
    Method,
    Expression,
    Switch,
}

#[derive(Default)]
struct List {
    baseline: Cost,
    position: Position,
    suspension: Suspension,
    // A type alias or annotation may introduce a function *type* whose
    // arrow is followed by an object type, not a statement list.
    possible_type: bool,
}

#[derive(Default, PartialEq)]
enum Suspension {
    #[default]
    None,
    UntilSemicolon,
    Sticky,
}

enum Frame {
    Group {
        end: u8,
        after: Position,
        division_after: bool,
    },
    Block(List, BodyKind),
    Declaration,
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
    fn after(&self, token: &[u8], previous: u8) -> Self {
        match token {
            b"(" | b"[" | b"{" | b"," | b";" | b":" | b"?" | b"=" | b"=>" | b"&" | b"|" | b"^"
            | b"~" | b"*" | b"%" | b"<" => Self::Regex,
            b"!" if matches!(self, Self::Regex) => Self::Regex,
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
    head_word: bool,
    operand: bool,
    jsx: bool,
    slash: Slash,
    pending: bool,
    templates: usize,
}

impl Boundaries {
    fn at_list(&self) -> bool {
        matches!(self.stack.last(), None | Some(Frame::Block(..)))
    }

    fn in_class(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Block(_, BodyKind::Class(_))))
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
        if s.starts_with(b"=>") {
            len = 2;
        }
        let token = &s[..len];
        let at_list = self.at_list();
        // Delay the reset through comments and trivia. An unbraced body
        // can end in a semicolon while its parent is still open.
        if std::mem::take(&mut self.pending)
            && !matches!(token, b"else" | b"while" | b"catch" | b"finally")
        {
            *cost = self.list.baseline;
            self.list.position = if self.in_class() { Member } else { Start };
            self.list.possible_type = false;
        }
        let pos = self.list.position;
        let head_word = std::mem::take(&mut self.head_word);
        let operand = std::mem::take(&mut self.operand);
        if self.templates == 0
            && let Some((offset, kind)) = body_header(s, self.jsx, pos, operand)
        {
            // Lookahead never advances the raw cost scan. For parameterized
            // heads only the matching group closer can authorize a body.
            self.next += offset;
            if s[offset] == b'(' {
                self.stack.push(Frame::Group {
                    end: b')',
                    after: Body(kind),
                    division_after: false,
                });
                self.list.position = Other;
                self.next += 1;
                self.previous = b'(';
                self.operand = true;
                self.slash = Slash::Regex;
            } else {
                self.list.position = Body(kind);
            }
            return Some(());
        }
        if at_list
            && matches!(pos, Start | Prefix)
            && let Some(header) = declaration_header(s, self.jsx)
        {
            // The header ends at the opening brace. Its contents are still
            // charged byte by byte, but the body is not a statement list.
            self.stack.push(Frame::Declaration);
            self.list.position = Other;
            self.previous = b'{';
            self.slash = Slash::Regex;
            self.next += header;
            return Some(());
        }
        let typed = matches!(
            pos,
            Parameters | Body(BodyKind::Expression | BodyKind::Declaration | BodyKind::Method)
        );
        if token == b"type" || (b == b':' && !typed) {
            self.list.possible_type = true;
        }
        self.list.position = match token {
            b"export" | b"default" | b"async" if matches!(pos, Start | Prefix) => Prefix,
            b"function" if matches!(pos, Start | Prefix) => Function,
            _ if pos == Function && is_word(b) => Name,
            b"return" | b"throw" if at_list => {
                if self.list.suspension != Suspension::Sticky {
                    self.list.suspension = Suspension::UntilSemicolon;
                }
                Other
            }
            b"const" | b"let" | b"class" if pos == Else => {
                self.list.suspension = Suspension::Sticky;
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
        let mut division_after_close = false;
        match b {
            b';' if at_list => {
                // A line break never ends the suspension. Even after `return`
                // a following brace is a group, so its semicolons do not count.
                if self.list.suspension == Suspension::UntilSemicolon {
                    self.list.suspension = Suspension::None;
                }
                self.pending = self.list.suspension == Suspension::None;
            }
            b':' if typed => {
                len = return_type(s).or_else(|| object_return_type(s))?;
                self.list.position = pos;
            }
            b'(' | b'[' => {
                let after = match (b, pos) {
                    (b'(', Name | Function) => Parameters,
                    (b'(', Control) => Block,
                    _ => Other,
                };
                self.stack.push(Frame::Group {
                    end: if b == b'(' { b')' } else { b']' },
                    after,
                    division_after: b == b'(' && !head_word,
                });
            }
            b'=' if token == b"=>" => {
                if !self.jsx || !self.list.possible_type {
                    self.list.position = Block;
                }
            }
            b'{' if self.templates == 0
                && matches!(pos, Start | Block | Else | Parameters | Body(_)) =>
            {
                let kind = match pos {
                    Body(kind) => kind,
                    Parameters => BodyKind::Declaration,
                    _ => BodyKind::Plain,
                };
                // A switch consequent keeps the SwitchCase ancestor even
                // after a semicolon has discarded its previous sibling.
                if kind == BodyKind::Switch {
                    cost.tokens += 1;
                    cost.chain += 1;
                }
                // The opening brace itself is charged by scan after this step.
                let outer = std::mem::replace(
                    &mut self.list,
                    List {
                        baseline: Cost {
                            tokens: cost.tokens + 1,
                            chain: cost.chain + 1,
                        },
                        position: if matches!(kind, BodyKind::Class(_)) {
                            Member
                        } else {
                            Start
                        },
                        ..List::default()
                    },
                );
                self.stack.push(Frame::Block(outer, kind));
            }
            b'{' => self.stack.push(Frame::Group {
                end: b'}',
                after: Other,
                division_after: false,
            }),
            b'`' => len = self.template_part(s)?,
            b')' | b']' | b'}' => match self.stack.pop()? {
                Frame::Template if b == b'}' => {
                    self.templates -= 1;
                    len = self.template_part(s)?;
                }
                Frame::Group {
                    end,
                    after,
                    division_after,
                } if b == end => {
                    self.list.position = after;
                    division_after_close = division_after;
                }
                Frame::Declaration if b == b'}' => {
                    self.list.position = Other;
                    self.pending =
                        self.stack.is_empty() && self.list.suspension == Suspension::None;
                }
                Frame::Block(outer, kind) if b == b'}' => {
                    // Do not infer a final field terminator from a newline.
                    if !matches!(kind, BodyKind::Class(_)) || pos == Member {
                        *cost = self.list.baseline;
                    }
                    self.list = outer;
                    self.list.position = AfterBlock;
                    self.pending =
                        ((matches!(kind, BodyKind::Declaration | BodyKind::Class(true))
                            && self.stack.is_empty())
                            || (kind == BodyKind::Method && self.in_class()))
                            && self.list.suspension == Suspension::None;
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
        self.operand = matches!(token, b"=" | b"(" | b"[" | b"," | b"=>" | b":" | b"?")
            || (matches!(token, b"return" | b"throw") && self.previous != b'.');
        self.head_word = matches!(
            token,
            b"if" | b"while" | b"for" | b"with" | b"catch" | b"switch" | b"function" | b"await"
        );
        self.slash = if division_after_close && !self.jsx {
            Slash::Division
        } else {
            self.slash.after(token, self.previous)
        };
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

/// Restricted lookahead for headers. Comments and expressions belong
/// to the main lexical state machine.
struct Header<'a>(&'a [u8]);

impl<'a> Header<'a> {
    fn eat(&mut self, part: &[u8]) -> bool {
        if let Some(rest) = self.0.strip_prefix(part) {
            self.0 = rest.trim_ascii_start();
            true
        } else {
            false
        }
    }

    fn word(&mut self) -> Option<&'a [u8]> {
        let n = self.0.iter().take_while(|&&b| is_word(b)).count();
        if n == 0 || self.0[0].is_ascii_digit() {
            return None;
        }
        let (name, rest) = self.0.split_at(n);
        self.0 = rest.trim_ascii_start();
        Some(name)
    }

    fn keyword(&mut self, word: &[u8]) -> bool {
        !self.0.get(word.len()).is_some_and(|&b| is_word(b)) && self.eat(word)
    }

    fn name(&mut self) -> Option<()> {
        self.word()?;
        while self.eat(b".") {
            self.word()?;
        }
        Some(())
    }

    fn qualified(&mut self) -> Option<()> {
        self.name()?;
        self.generics()
    }

    fn generics(&mut self) -> Option<()> {
        if !self.0.starts_with(b"<") {
            return Some(());
        }
        let mut depth = 0;
        for (i, &b) in self.0.iter().enumerate() {
            match b {
                b'<' => depth += 1,
                b'>' => depth -= 1,
                b'.' | b',' | b'|' | b'&' | b'[' | b']' => (),
                b if is_word(b) || b.is_ascii_whitespace() => (),
                _ => return None,
            }
            if depth == 0 {
                self.0 = self.0[i + 1..].trim_ascii_start();
                return Some(());
            }
        }
        None
    }

    fn type_parameters(&mut self) -> Option<()> {
        if !self.eat(b"<") {
            return Some(());
        }
        let mut ends = vec![b'>'];
        while !ends.is_empty() && ends.len() <= 128 {
            let (&b, rest) = self.0.split_first()?;
            match b {
                b'<' => ends.push(b'>'),
                b'{' => ends.push(b'}'),
                b'[' => ends.push(b']'),
                b'>' | b'}' | b']' if ends.pop() == Some(b) => (),
                b'=' if ends.len() == 1 && !matches!(rest.first(), Some(b'>' | b'=')) => (),
                b';' if ends.last() == Some(&b'}') => (),
                b'.' | b',' | b'|' | b'&' | b':' | b'?' => (),
                _ if is_word(b) || b.is_ascii_whitespace() => (),
                _ => return None,
            }
            self.0 = rest;
        }
        self.0 = self.0.trim_ascii_start();
        ends.is_empty().then_some(())
    }

    fn base(&mut self) -> Option<()> {
        if Header(self.0).keyword(b"class") || Header(self.0).keyword(b"function") {
            return None;
        }
        self.name()?;
        let args = self.0;
        self.type_parameters()?;
        (!args[..args.len() - self.0.len()].contains(&b'{')).then_some(())
    }
}

fn body_header(s: &[u8], jsx: bool, pos: Position, operand: bool) -> Option<(usize, BodyKind)> {
    use BodyKind::*;
    let statement = matches!(pos, Position::Start | Position::Prefix);
    if !(statement || operand || pos == Position::Member) || !is_word(s[0]) {
        return None;
    }
    let s = &s[..s.len().min(4096)];
    let mut h = Header(s);
    let (kind, opener) = if pos == Position::Member {
        h.keyword(b"static");
        if !h.keyword(b"get") && !h.keyword(b"set") {
            h.keyword(b"async");
        }
        h.eat(b"*");
        h.word()?;
        (Method, b'(')
    } else {
        let default = statement && h.keyword(b"export") && h.keyword(b"default");
        let declare = statement && h.keyword(b"declare");
        let abstract_class = statement && h.keyword(b"abstract");
        if h.keyword(b"class") {
            if !Header(h.0).keyword(b"extends") && !Header(h.0).keyword(b"implements") {
                if statement && !default {
                    h.word()?;
                } else {
                    h.word();
                }
            } else if statement && !default {
                return None;
            }
            h.type_parameters()?;
            if h.keyword(b"extends") {
                h.base()?;
            }
            if h.keyword(b"implements") {
                h.base()?;
                while h.eat(b",") {
                    h.base()?;
                }
            }
            (Class(statement), b'{')
        } else if abstract_class {
            return None;
        } else if statement && h.keyword(b"switch") {
            (Switch, b'(')
        } else if declare && h.keyword(b"global") {
            (Declaration, b'{')
        } else if statement && (Header(h.0).keyword(b"module") || Header(h.0).keyword(b"namespace"))
        {
            let start = h.0;
            let module = h.word()? == b"module";
            if start[..start.len() - h.0.len()]
                .iter()
                .any(|b| matches!(b, b'\r' | b'\n'))
            {
                return None;
            }
            if declare && module && matches!(h.0.first(), Some(b'\'' | b'"')) {
                let len = literal_len(h.0)?;
                if h.0[..len]
                    .iter()
                    .any(|b| !b.is_ascii() || matches!(b, b'\\' | b'\r' | b'\n'))
                {
                    return None;
                }
                h.0 = h.0[len..].trim_ascii_start();
            } else {
                h.name()?;
            }
            (Declaration, b'{')
        } else {
            h.keyword(b"async");
            h.keyword(b"function").then_some(())?;
            h.eat(b"*");
            if statement {
                h.word()?;
                h.0.starts_with(b"<").then_some(())?;
                h.type_parameters()?;
                (Declaration, b'(')
            } else {
                h.word();
                (Expression, b'(')
            }
        }
    };
    let end = s.len() - h.0.len();
    (h.0.first() == Some(&opener) && !(jsx && s[..end].contains(&b'<'))).then_some((end, kind))
}

fn return_type(s: &[u8]) -> Option<usize> {
    let mut ty = Header(s[1..].trim_ascii_start());
    loop {
        ty.qualified()?;
        ty.eat(b"[]");
        if !ty.eat(b"|") && !ty.eat(b"&") {
            break;
        }
    }
    ty.0.starts_with(b"{").then_some(s.len() - ty.0.len())
}

/// Only a recognized parameter list can enter this fallback. Object fields
/// and generic arguments nest without using the parser's call stack.
fn object_return_type(s: &[u8]) -> Option<usize> {
    enum Expect {
        Field,
        Type,
        End,
    }
    let mut h = Header(s[1..].trim_ascii_start());
    let mut ends = Vec::new();
    let mut saw_object = false;
    let mut next = Expect::Type;
    while ends.len() <= MAX_DEPTH {
        next = match next {
            Expect::Field if h.eat(b"}") => {
                ends.pop();
                Expect::End
            }
            Expect::Field => {
                h.word()?;
                h.eat(b"?");
                h.eat(b":").then_some(())?;
                Expect::Type
            }
            Expect::Type if h.eat(b"{") => {
                saw_object = true;
                ends.push(b'}');
                Expect::Field
            }
            Expect::Type => {
                if h.0.first()?.is_ascii_digit() && ends.last() == Some(&b'}') {
                    let digits = h.0.iter().take_while(|b| b.is_ascii_digit()).count();
                    h.0 = h.0[digits..].trim_ascii_start();
                    Expect::End
                } else {
                    h.name()?;
                    if h.eat(b"<") {
                        ends.push(b'>');
                        Expect::Type
                    } else {
                        Expect::End
                    }
                }
            }
            Expect::End => {
                h.eat(b"[]");
                match ends.last() {
                    None => {
                        return (saw_object && h.0.starts_with(b"{"))
                            .then_some(s.len() - h.0.len());
                    }
                    Some(_) if h.eat(b"|") || h.eat(b"&") => Expect::Type,
                    Some(b'}') if h.eat(b";") || h.eat(b",") => Expect::Field,
                    Some(b'>') if h.eat(b",") => Expect::Type,
                    Some(&end) if h.eat(&[end]) => {
                        ends.pop();
                        Expect::End
                    }
                    _ => return None,
                }
            }
        };
    }
    None
}

fn declaration_header(s: &[u8], jsx: bool) -> Option<usize> {
    let mut h = Header(s);
    if h.keyword(b"export") {
        h.keyword(b"default");
    }
    if !h.keyword(b"declare") {
        h.keyword(b"abstract");
    }
    let kind = h.word()?;
    match kind {
        b"interface" => {
            h.word()?;
            h.generics()?;
            if h.keyword(b"extends") {
                // In `extends class {} {}`, the first brace pair belongs
                // to the base expression, not the declaration.
                if Header(h.0).keyword(b"class") {
                    return None;
                }
                h.qualified()?;
                while h.eat(b",") {
                    h.qualified()?;
                }
            }
            if h.keyword(b"implements") {
                h.qualified()?;
                while h.eat(b",") {
                    h.qualified()?;
                }
            }
        }
        b"enum" => {
            h.word()?;
        }
        _ => return None,
    }
    let end = s.len() - h.0.len();
    (h.0.starts_with(b"{") && !(jsx && s[..end].contains(&b'<'))).then_some(end + 1)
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
