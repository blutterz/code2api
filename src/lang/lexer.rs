//! Tokenizer for Java and Kotlin sources.
//!
//! Coordinates follow the host convention: 0-based lines, 0-based **UTF-16** columns,
//! byte offsets for slicing the source. Doc comments are kept out of the token stream
//! and attached to the token that follows them, so `KDoc`/`Javadoc` survives into the
//! declaration model instead of being lost as whitespace.

use super::issue::Issue;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Identifier or keyword; keywords are matched on `text` by the parsers.
    Ident,
    Punct,
    Str,
    Char,
    Num,
    /// `@Name`, `@a.b.Name` or `@get:Name` (`target` carries `get`).
    Ann,
}

#[derive(Clone, Copy, Debug)]
pub struct Tok<'a> {
    pub kind: Kind,
    /// Source slice: the identifier, the punctuation, the annotation name (without `@`
    /// or target), or a string literal **including** its quotes.
    pub text: &'a str,
    /// Kotlin annotation use-site target: `get`, `set`, `field`, `param`, `property`, …
    pub target: Option<&'a str>,
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub col: u32,
    /// Index into [`Lexed::docs`]: the doc comment that precedes this token.
    pub doc: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Doc<'a> {
    /// Raw comment, delimiters included.
    pub text: &'a str,
    pub line: u32,
}

pub struct Lexed<'a> {
    pub ts: Vec<Tok<'a>>,
    pub docs: Vec<Doc<'a>>,
    pub issues: Vec<Issue>,
}

impl<'a> Lexed<'a> {
    /// The doc text of a token, if any.
    pub fn doc_of(&self, t: &Tok<'a>) -> Option<&'a str> {
        t.doc.map(|i| self.docs[i as usize].text)
    }
}

const ANN_TARGETS: &[&str] = &["get", "set", "setparam", "field", "param", "property", "receiver", "delegate"];

/// Punctuation that must lex as one token, longest first within a group.
const MULTI_PUNCT: &[&str] =
    &["===", "!==", "->", "::", "..", "?:", "?.", "!!", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/="];

pub fn lex(src: &str, kotlin: bool) -> Lexed<'_> {
    let mut l = Lexer {
        src,
        chars: src.char_indices().collect(),
        i: 0,
        line: 0,
        col: 0,
        tl: 0,
        tc: 0,
        ts: Vec::new(),
        raw_docs: Vec::new(),
        issues: Vec::new(),
        pending_doc: None,
        kotlin,
    };
    l.run();
    let docs = l.raw_docs.iter().map(|d| Doc { text: &src[d.sb..d.eb], line: d.line }).collect();
    Lexed { ts: l.ts, docs, issues: l.issues }
}

struct RawDoc {
    sb: usize,
    eb: usize,
    line: u32,
}

struct Lexer<'a> {
    src: &'a str,
    chars: Vec<(usize, char)>,
    i: usize,
    line: u32,
    col: u32,
    /// Line/column recorded when the current token began.
    tl: u32,
    tc: u32,
    ts: Vec<Tok<'a>>,
    raw_docs: Vec<RawDoc>,
    issues: Vec<Issue>,
    pending_doc: Option<u32>,
    kotlin: bool,
}

impl<'a> Lexer<'a> {
    fn run(&mut self) {
        while self.i < self.chars.len() {
            let c = self.chars[self.i].1;
            if c == '\n' || c.is_whitespace() {
                self.bump();
                continue;
            }
            if c == '/' && self.peek(1) == Some('/') {
                self.line_comment();
                continue;
            }
            if c == '/' && self.peek(1) == Some('*') {
                self.block_comment();
                continue;
            }
            let before = self.ts.len();
            self.token();
            if self.ts.len() > before && self.pending_doc.is_some() {
                self.ts[before].doc = self.pending_doc.take();
            }
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.i + ahead).map(|&(_, c)| c)
    }

    fn at(&self, idx: usize) -> Option<char> {
        self.chars.get(idx).map(|&(_, c)| c)
    }

    fn byte(&self, idx: usize) -> usize {
        self.chars.get(idx).map(|&(b, _)| b).unwrap_or(self.src.len())
    }

    /// Consumes one character, tracking line and UTF-16 column.
    fn bump(&mut self) {
        let c = self.chars[self.i].1;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 0;
        } else {
            self.col += c.len_utf16() as u32;
        }
    }

    fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            if self.i < self.chars.len() {
                self.bump();
            }
        }
    }

    fn slice(&self, from: usize, to: usize) -> &'a str {
        &self.src[self.byte(from)..self.byte(to)]
    }

    fn push(&mut self, kind: Kind, text: &'a str, target: Option<&'a str>, start: usize) {
        self.ts.push(Tok {
            kind,
            text,
            target,
            start: self.byte(start),
            end: self.byte(self.i),
            line: self.tl,
            col: self.tc,
            doc: None,
        });
    }

    fn issue(&mut self, line: u32, col: u32, message: &str) {
        self.issues.push(Issue::new(line, col, "lexer", message.to_string()));
    }

    fn line_comment(&mut self) {
        let start = self.i;
        let line = self.line;
        // A run of `///` lines reads as one doc block: people write KDoc that way in Kotlin,
        // and the prior art supports it for Java too.
        let triple = self.peek(2) == Some('/') && self.peek(3) != Some('/');
        while self.i < self.chars.len() && self.at(self.i) != Some('\n') {
            self.bump();
        }
        if !triple {
            return;
        }
        let eb = self.byte(self.i);
        // Continue the open doc block when this `///` line sits directly beneath it.
        if let Some(idx) = self.pending_doc {
            let d = &self.raw_docs[idx as usize];
            let last = d.line + self.src[d.sb..d.eb].matches('\n').count() as u32;
            if last + 1 == line {
                self.raw_docs[idx as usize].eb = eb;
                return;
            }
        }
        self.raw_docs.push(RawDoc { sb: self.byte(start), eb, line });
        self.pending_doc = Some((self.raw_docs.len() - 1) as u32);
    }

    fn block_comment(&mut self) {
        let start = self.i;
        let line = self.line;
        let doc = self.peek(2) == Some('*') && self.peek(3) != Some('/');
        let mut depth = 0usize;
        while self.i < self.chars.len() {
            let c = self.at(self.i);
            if c == Some('/') && self.peek(1) == Some('*') && (self.kotlin || depth == 0) {
                depth += 1;
                self.bump_n(2);
                continue;
            }
            if c == Some('*') && self.peek(1) == Some('/') {
                depth -= 1;
                self.bump_n(2);
                if depth == 0 {
                    break;
                }
                continue;
            }
            self.bump();
        }
        if depth != 0 {
            self.issue(line, self.tc, "未闭合的块注释");
        }
        if doc {
            self.raw_docs.push(RawDoc { sb: self.byte(start), eb: self.byte(self.i), line });
            self.pending_doc = Some((self.raw_docs.len() - 1) as u32);
        }
    }

    fn token(&mut self) {
        self.tl = self.line;
        self.tc = self.col;
        let c = self.chars[self.i].1;
        let start = self.i;
        match c {
            '@' => self.annotation(start),
            '"' => self.string(start),
            '\'' => self.char_lit(start),
            _ if c.is_ascii_digit() => self.number(start),
            '`' if self.kotlin => {
                self.bump();
                while self.i < self.chars.len() && self.at(self.i) != Some('`') {
                    self.bump();
                }
                if self.i < self.chars.len() {
                    self.bump();
                }
                let text = self.slice(start, self.i);
                self.push(Kind::Ident, text, None, start);
            }
            _ if ident_start(c) => {
                while self.i < self.chars.len() && ident_part(self.at(self.i).unwrap()) {
                    self.bump();
                }
                let text = self.slice(start, self.i);
                self.push(Kind::Ident, text, None, start);
            }
            _ => {
                if let Some(p) = MULTI_PUNCT.iter().copied().find(|p| p.starts_with(c) && self.matches(p)) {
                    self.bump_n(p.chars().count());
                    self.push(Kind::Punct, p, None, start);
                    return;
                }
                let text = self.slice(start, start + 1);
                self.bump();
                self.push(Kind::Punct, text, None, start);
            }
        }
    }

    fn matches(&self, p: &str) -> bool {
        p.chars().skip(1).enumerate().all(|(k, ch)| self.at(self.i + k + 1) == Some(ch))
    }

    fn annotation(&mut self, start: usize) {
        self.bump(); // '@'
        if self.at(self.i) == Some('[') {
            // Kotlin `@[A B]` expands to several annotations; not something declarations need.
            return;
        }
        let name = self.i;
        self.read_dotted();
        if name == self.i {
            return;
        }
        let head = self.slice(name, self.i);
        let mut target = None;
        if self.kotlin
            && self.peek(0) == Some(':')
            && self.peek(1).is_some_and(ident_start)
            && ANN_TARGETS.contains(&head)
        {
            target = Some(head);
            self.bump(); // ':'
            self.read_dotted();
        }
        let full = self.slice(name, self.i);
        let text = target.map_or(full, |t| &full[t.len() + 1..]);
        self.push(Kind::Ann, text, target, start);
    }

    fn read_dotted(&mut self) {
        if !self.at(self.i).is_some_and(ident_start) {
            return;
        }
        loop {
            while self.i < self.chars.len() && self.at(self.i).is_some_and(ident_part) {
                self.bump();
            }
            if self.peek(0) == Some('.') && self.peek(1).is_some_and(ident_start) {
                self.bump();
                continue;
            }
            break;
        }
    }

    fn string(&mut self, start: usize) {
        if self.peek(1) == Some('"') && self.peek(2) == Some('"') {
            self.bump_n(3);
            while self.i < self.chars.len() {
                if self.at(self.i) == Some('"') && self.peek(1) == Some('"') && self.peek(2) == Some('"') {
                    self.bump_n(3);
                    break;
                }
                self.bump();
            }
            if self.i >= self.chars.len() {
                self.issue(self.tl, self.tc, "未闭合的三引号字符串");
            }
            let text = self.slice(start, self.i);
            self.push(Kind::Str, text, None, start);
            return;
        }
        self.bump();
        let mut closed = false;
        while self.i < self.chars.len() {
            let c = self.at(self.i).unwrap();
            if c == '\\' {
                self.bump_n(2);
                continue;
            }
            if c == '\n' {
                break;
            }
            self.bump();
            if c == '"' {
                closed = true;
                break;
            }
        }
        if !closed {
            self.issue(self.tl, self.tc, "字符串未在行内闭合");
        }
        let text = self.slice(start, self.i);
        self.push(Kind::Str, text, None, start);
    }

    fn char_lit(&mut self, start: usize) {
        self.bump();
        while self.i < self.chars.len() {
            let c = self.at(self.i).unwrap();
            if c == '\\' {
                self.bump_n(2);
                continue;
            }
            self.bump();
            if c == '\'' {
                break;
            }
            if c == '\n' {
                break;
            }
        }
        let text = self.slice(start, self.i);
        self.push(Kind::Char, text, None, start);
    }

    fn number(&mut self, start: usize) {
        while self.i < self.chars.len() {
            let c = self.at(self.i).unwrap();
            if !(c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                break;
            }
            self.bump();
        }
        let text = self.slice(start, self.i);
        self.push(Kind::Num, text, None, start);
    }
}

/// Words that can never be a type name: modifiers, structural keywords, clause keywords.
/// Java primitives and contextual names (`record` bodies, `out`/`in`) are deliberately absent.
const NON_TYPE: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "native",
    "synchronized",
    "transient",
    "volatile",
    "strictfp",
    "default",
    "throws",
    "throw",
    "new",
    "class",
    "interface",
    "enum",
    "extends",
    "implements",
    "fun",
    "val",
    "var",
    "object",
    "package",
    "import",
    "if",
    "else",
    "for",
    "while",
    "return",
    "when",
    "try",
    "catch",
    "finally",
    "do",
    "break",
    "continue",
    "sealed",
    "data",
    "inner",
    "companion",
    "open",
    "override",
    "operator",
    "infix",
    "tailrec",
    "external",
    "suspend",
    "reified",
    "lateinit",
    "const",
    "vararg",
    "expect",
    "actual",
    "typealias",
    "annotation",
    "record",
    "where",
    "this",
    "super",
    "true",
    "false",
    "null",
];

/// Whether a word may name a type.
pub fn ident_like(w: &str) -> bool {
    !NON_TYPE.contains(&w)
}

/// True for `public`, `static`, … — words that lead a declaration before its type.
pub fn is_modifier(w: &str) -> bool {
    matches!(
        w,
        "public"
            | "protected"
            | "private"
            | "internal"
            | "static"
            | "final"
            | "abstract"
            | "native"
            | "synchronized"
            | "transient"
            | "volatile"
            | "strictfp"
            | "default"
            | "sealed"
            | "non"
            | "permits"
            | "open"
            | "override"
            | "operator"
            | "infix"
            | "tailrec"
            | "external"
            | "suspend"
            | "inline"
            | "reified"
            | "lateinit"
            | "const"
            | "vararg"
            | "inner"
            | "data"
            | "value"
            | "companion"
            | "expect"
            | "actual"
            | "crossinline"
            | "noinline"
    )
}

fn ident_start(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}

fn ident_part(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

/// Token text, `""` past the end so parsers can peek freely.
pub fn text<'a>(ts: &[Tok<'a>], i: usize) -> &'a str {
    ts.get(i).map(|t| t.text).unwrap_or("")
}

pub fn kind(ts: &[Tok<'_>], i: usize) -> Option<Kind> {
    ts.get(i).map(|t| t.kind)
}

/// Joins token texts with no separator: turns `List < String >` into `List<String>`.
pub fn joined(ts: &[Tok<'_>]) -> String {
    ts.iter().map(|t| t.text).collect()
}

/// Index after the bracket group opening at `i` (`(`, `[`, `{`).
pub fn skip_group(ts: &[Tok<'_>], i: usize) -> usize {
    let Some(open) = ts.get(i).map(|t| t.text) else { return i };
    if !matches!(open, "(" | "[" | "{") {
        return i + 1;
    }
    let mut depth = 0usize;
    let mut k = i;
    while k < ts.len() {
        let t = ts[k].text;
        if matches!(t, "(" | "[" | "{") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}") {
            depth -= 1;
            if depth == 0 {
                return k + 1;
            }
        }
        k += 1;
    }
    k
}

/// Splits at depth-0 occurrences of `sep`.
pub fn split_depth0<'a>(ts: &'a [Tok<'a>], sep: &str) -> Vec<&'a [Tok<'a>]> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, t) in ts.iter().enumerate() {
        if matches!(t.text, "(" | "[" | "{") {
            depth += 1;
        } else if matches!(t.text, ")" | "]" | "}") {
            depth -= 1;
        } else if depth == 0 && t.text == sep {
            out.push(&ts[start..i]);
            start = i + 1;
        }
    }
    out.push(&ts[start..]);
    out
}
