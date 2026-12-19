//! Type expressions: `List<Map<String, ?>>`, `int[]`, `String?`, `(Int) -> Unit`.
//!
//! Names are kept **as written**. Which class `R` refers to is a question for the resolver
//! (imports, enclosing generics, star-imports), so nothing here needs a project index and
//! everything here can be tested against a plain string.

use super::lexer::{Kind, Tok, ident_like, kind, text};

/// A type reference with its nullability, which Kotlin writes after the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ty {
    pub kind: TyKind,
    /// Kotlin `String?`. Java has no such marker; `@Nullable` is handled by the resolver.
    pub nullable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TyKind {
    /// `java.util.List`, `String`, `T` — dotted name plus type arguments.
    Name { name: String, args: Vec<Ty> },
    /// Java `int[]`, Kotlin `Array<T>` is a plain [`TyKind::Name`].
    Array { el: Box<Ty> },
    /// `?`, `? extends Number`, `Map<*, *>` (`*`), Kotlin `out T`.
    Wildcard { bound: Option<Box<Ty>>, lower: bool },
    /// Kotlin function type: `(Int, String) -> Unit`, `String.() -> Boolean`.
    Function { params: Vec<Ty>, receiver: Option<Box<Ty>>, ret: Box<Ty>, suspend: bool },
}

impl Ty {
    pub fn name(name: &str) -> Self {
        Self { kind: TyKind::Name { name: name.to_string(), args: Vec::new() }, nullable: false }
    }

    pub fn unit() -> Self {
        Self::name("void")
    }

    pub fn args(&self) -> &[Ty] {
        match &self.kind {
            TyKind::Name { args, .. } => args,
            _ => &[],
        }
    }

    /// Last dotted segment: `java.util.List` → `List`.
    pub fn simple(&self) -> &str {
        match &self.kind {
            TyKind::Name { name, .. } => name.rsplit('.').next().unwrap_or(name),
            _ => "",
        }
    }

    pub fn is(&self, name: &str) -> bool {
        matches!(&self.kind, TyKind::Name { .. } if self.simple() == name)
    }

    /// Recurses through arrays: `List<String>[]` → `List`.
    pub fn base_simple(&self) -> &str {
        let mut cur = self;
        loop {
            match &cur.kind {
                TyKind::Name { name, .. } => return name.rsplit('.').next().unwrap_or(name),
                TyKind::Array { el } => cur = el,
                TyKind::Wildcard { bound, .. } => match bound {
                    Some(b) => cur = b,
                    None => return "",
                },
                TyKind::Function { .. } => return "",
            }
        }
    }

    /// Strips type arguments, keeping nullability and array depth.
    pub fn erase(&self) -> Ty {
        Ty {
            kind: match &self.kind {
                TyKind::Name { name, .. } => TyKind::Name { name: name.clone(), args: Vec::new() },
                TyKind::Array { el } => TyKind::Array { el: Box::new(el.erase()) },
                TyKind::Wildcard { bound, lower } => {
                    TyKind::Wildcard { bound: bound.as_ref().map(|b| Box::new(b.erase())), lower: *lower }
                }
                TyKind::Function { ret, .. } => {
                    TyKind::Function { params: Vec::new(), receiver: None, ret: Box::new(ret.erase()), suspend: false }
                }
            },
            nullable: self.nullable,
        }
    }

    /// Text as it would be written in source: for logs, issues and the Details pane.
    pub fn display(&self) -> String {
        match &self.kind {
            TyKind::Name { name, args } => {
                let mut s = name.clone();
                if !args.is_empty() {
                    s.push('<');
                    s.push_str(&args.iter().map(Ty::display).collect::<Vec<_>>().join(", "));
                    s.push('>');
                }
                if self.nullable {
                    s.push('?');
                }
                s
            }
            TyKind::Array { el } => format!("{}[]", el.display()),
            TyKind::Wildcard { bound, lower } => match bound {
                Some(b) => format!("? {} {}", if *lower { "super" } else { "extends" }, b.display()),
                None => "?".to_string(),
            },
            TyKind::Function { params, receiver, ret, suspend } => {
                let mut s = String::new();
                if *suspend {
                    s.push_str("suspend ");
                }
                if let Some(r) = receiver {
                    s.push_str(&r.display());
                    s.push('.');
                }
                s.push('(');
                s.push_str(&params.iter().map(Ty::display).collect::<Vec<_>>().join(", "));
                s.push_str(") -> ");
                s.push_str(&ret.display());
                s
            }
        }
    }
}

/// Parses a full token slice as one type; `None` when it does not start with a type.
pub fn parse_type(ts: &[Tok<'_>]) -> Option<Ty> {
    let (ty, i) = parse_at(ts, 0)?;
    let rest = &ts[i..];
    // A trailing `;`, `=`, `,` or an annotation on the next declaration is fine: the
    // caller sliced loosely.
    rest.iter().all(|t| matches!(t.text, ";" | "=" | ",") || t.kind == Kind::Ann).then_some(ty)
}

/// Parses a type from a source string (`List<String>`), e.g. from an LSP hover.
pub fn parse_type_str(src: &str, kotlin: bool) -> Option<Ty> {
    let lexed = super::lexer::lex(src, kotlin);
    parse_type(&lexed.ts)
}

/// `(type, index after it)`.
pub fn parse_at(ts: &[Tok<'_>], at: usize) -> Option<(Ty, usize)> {
    let mut i = skip_annotations(ts, at);
    match kind(ts, i)? {
        _ if text(ts, i) == "(" => return parse_function(ts, i, None, false),
        _ if matches!(text(ts, i), "suspend" | "fun") && kind(ts, i) == Some(Kind::Ident) => {
            let suspend = text(ts, i) == "suspend";
            let j = i + 1;
            if !suspend {
                // Kotlin anonymous function type: `fun (Int): Unit`.
                if text(ts, j) != "(" {
                    return None;
                }
            }
            return parse_function(ts, j, None, suspend);
        }
        _ if matches!(text(ts, i), "?" | "*") => {
            let j = i + 1;
            if matches!(text(ts, j), "extends" | "super") {
                let lower = text(ts, j) == "super";
                let (bound, k) = parse_at(ts, j + 1)?;
                return Some((
                    Ty { kind: TyKind::Wildcard { bound: Some(Box::new(bound)), lower }, nullable: false },
                    k,
                ));
            }
            return Some((Ty { kind: TyKind::Wildcard { bound: None, lower: false }, nullable: false }, j));
        }
        Kind::Ident => {}
        _ => return None,
    }
    // Kotlin variance and `ann.Array<T>` style prefixes.
    if matches!(text(ts, i), "in" | "out") {
        i += 1;
    }
    let mut name = String::new();
    loop {
        if kind(ts, i)? != Kind::Ident {
            return None;
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(text(ts, i));
        i += 1;
        if text(ts, i) != "." {
            break;
        }
        i += 1;
        if kind(ts, i) != Some(Kind::Ident) {
            return None;
        }
    }
    if text(ts, i) == "<" {
        let (args, j) = parse_args(ts, i + 1)?;
        i = j;
        return finish(ts, i, TyKind::Name { name, args });
    }
    finish(ts, i, TyKind::Name { name, args: Vec::new() })
}

/// Index after `<A, B>` given the position of the opening `<`.
///
/// The lexer never produces `>>`, so each `>` closes exactly one level.
fn parse_args(ts: &[Tok<'_>], mut i: usize) -> Option<(Vec<Ty>, usize)> {
    let mut args = Vec::new();
    loop {
        if text(ts, i) == ">" {
            return Some((args, i + 1));
        }
        if i >= ts.len() {
            return None;
        }
        let (ty, j) = parse_at(ts, i)?;
        args.push(ty);
        i = j;
        match text(ts, i) {
            "," => i += 1,
            ">" => return Some((args, i + 1)),
            _ => return None,
        }
    }
}

/// Applies a trailing `?` (Kotlin nullability) and `[]` (Java array) to a parsed kind.
fn finish(ts: &[Tok<'_>], mut i: usize, kind: TyKind) -> Option<(Ty, usize)> {
    let mut ty = Ty { kind, nullable: false };
    // Kotlin `String?`; `a?.b` is impossible inside a type slice, so a lone `?` always binds here.
    if text(ts, i) == "?" {
        ty.nullable = true;
        i += 1;
    }
    // Java `String[]`, and the Kotlin `Array<T>?[]` nobody writes.
    while text(ts, i) == "[" && text(ts, i + 1) == "]" {
        ty = Ty { kind: TyKind::Array { el: Box::new(ty) }, nullable: false };
        i += 2;
    }
    // Kotlin receiver function type: `String.() -> Unit`.
    if text(ts, i) == "." && text(ts, i + 1) == "(" {
        return parse_function(ts, i + 1, Some(Box::new(ty)), false);
    }
    if text(ts, i) == "->" {
        return parse_function(ts, i, Some(Box::new(ty)), false);
    }
    Some((ty, i))
}

/// `(A, B) -> C` starting at the opening paren, or `T -> C` for a bare receiver.
fn parse_function(ts: &[Tok<'_>], mut i: usize, receiver: Option<Box<Ty>>, suspend: bool) -> Option<(Ty, usize)> {
    let mut params = Vec::new();
    if text(ts, i) == "(" {
        i += 1;
        loop {
            if text(ts, i) == ")" {
                i += 1;
                break;
            }
            // Kotlin allows parameter names in function types: `(name: Int) -> Unit`.
            if kind(ts, i) == Some(Kind::Ident) && text(ts, i + 1) == ":" {
                i += 2;
            }
            let (p, j) = parse_at(ts, i)?;
            params.push(p);
            i = j;
            if text(ts, i) == "," {
                i += 1;
            } else if text(ts, i) == ")" {
                i += 1;
                break;
            } else {
                return None;
            }
        }
    }
    if text(ts, i) != "->" {
        // Not a function type after all: a parenthesised type `(List<String>)`.
        if params.len() == 1 && receiver.is_none() && !suspend {
            return Some((params.remove(0), i));
        }
        return None;
    }
    let (ret, j) = parse_at(ts, i + 1)?;
    Some((Ty { kind: TyKind::Function { params, receiver, ret: Box::new(ret), suspend }, nullable: false }, j))
}

/// Skips `@Nullable`, `@field:Json` and `@Ann(...)` written in front of a type.
fn skip_annotations(ts: &[Tok<'_>], mut i: usize) -> usize {
    while kind(ts, i) == Some(Kind::Ann) {
        i += 1;
        if text(ts, i) == "(" {
            i = super::lexer::skip_group(ts, i);
        }
    }
    i
}

/// True for a token that can start a type.
pub fn looks_like_type(ts: &[Tok<'_>], i: usize) -> bool {
    match kind(ts, i) {
        Some(Kind::Ann) => true,
        Some(Kind::Ident) => ident_like(text(ts, i)),
        Some(Kind::Punct) => text(ts, i) == "(",
        _ => false,
    }
}
