//! Pieces both grammars share: header, annotations, token regions, argument lists, literals.

use super::jvm::{AnnArg, AnnValue, Annotation, Arg, Import, Super};
use super::lexer::{Kind, Tok, kind, text};
use super::typeexpr::{Ty, parse_at};

/// Collects a dotted name (`a.b.C`, `a.b.*`) starting at `i`.
pub fn dotted(ts: &[Tok<'_>], mut i: usize, allow_star: bool) -> (String, usize) {
    let mut out = String::new();
    while kind(ts, i) == Some(Kind::Ident) {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(text(ts, i));
        i += 1;
        if text(ts, i) != "." {
            break;
        }
        i += 1;
        if allow_star && text(ts, i) == "*" {
            out.push('*');
            i += 1;
            break;
        }
        if kind(ts, i) != Some(Kind::Ident) {
            out.push('.');
            break;
        }
    }
    (out, i)
}

/// Reads `package` and `import` clauses from anywhere in the file: both keywords are
/// reserved, so a match is never an identifier.
pub fn header(ts: &[Tok<'_>], kotlin: bool) -> (String, Vec<Import>) {
    let mut package = String::new();
    let mut imports = Vec::new();
    let mut i = 0;
    while i < ts.len() {
        match text(ts, i) {
            "package" => {
                let (path, j) = dotted(ts, i + 1, false);
                if !path.is_empty() && package.is_empty() {
                    package = path;
                }
                i = decl_end(ts, j, kotlin);
            }
            "import" => {
                let mut j = i + 1;
                let static_ = text(ts, j) == "static";
                if static_ {
                    j += 1;
                }
                let (mut path, k) = dotted(ts, j, true);
                let wildcard = path.ends_with('*');
                if wildcard {
                    path.pop();
                }
                let mut alias = None;
                let mut alias_at = None;
                if text(ts, k) == "as" && kind(ts, k + 1) == Some(Kind::Ident) {
                    alias = Some(text(ts, k + 1).to_string());
                    alias_at = Some(k + 1);
                }
                if !path.is_empty() {
                    imports.push(Import { path, wildcard, static_, alias });
                }
                i = decl_end(ts, if alias_at.is_some() { k + 2 } else { k }, kotlin);
            }
            _ => i += 1,
        }
    }
    (package, imports)
}

/// Index past a clause: the `;` in Java, the end of the line in Kotlin.
pub fn decl_end(ts: &[Tok<'_>], i: usize, kotlin: bool) -> usize {
    if kotlin {
        let line = ts.get(i.saturating_sub(1)).map(|t| t.line).unwrap_or(0);
        let mut j = i;
        while j < ts.len() && ts[j].line == line {
            j += 1;
        }
        j
    } else if text(ts, i) == ";" {
        i + 1
    } else {
        i
    }
}

/// Index of the closer matching the opener at `i`; `i` when the group never closes.
pub fn matching(ts: &[Tok<'_>], i: usize) -> usize {
    if !matches!(text(ts, i), "(" | "[" | "{") {
        return i;
    }
    super::lexer::skip_group(ts, i).saturating_sub(1)
}

/// Splits a Java-style body into declarations: each ends at a depth-0 `;` or after a depth-0 block.
pub fn regions(ts: &[Tok<'_>], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = from;
    while i < to {
        let start = i;
        let mut depth = 0usize;
        while i < to {
            let t = text(ts, i);
            if depth == 0 && t == ";" {
                i += 1;
                break;
            }
            if depth == 0 && t == "{" {
                i = matching(ts, i) + 1;
                break;
            }
            if matches!(t, "(" | "[" | "{") {
                depth += 1;
            } else if matches!(t, ")" | "]" | "}") {
                depth = depth.saturating_sub(1);
            }
            i += 1;
        }
        if i > start {
            out.push((start, i));
        } else {
            i += 1;
        }
    }
    out
}

/// Splits at depth-0 commas, brackets and angle brackets counted.
pub fn split_commas(ts: &[Tok<'_>], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = from;
    for i in from..to {
        let t = text(ts, i);
        if matches!(t, "(" | "[" | "{" | "<") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}" | ">") {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && t == "," {
            out.push((start, i));
            start = i + 1;
        }
    }
    if to > start {
        out.push((start, to));
    }
    out
}

/// Reads `@Ann`, `@Ann(...)`, Kotlin `@get:Ann`: returns the annotations and the index after.
pub fn annotations(ts: &[Tok<'_>], mut i: usize) -> (Vec<Annotation>, usize) {
    let mut out = Vec::new();
    while kind(ts, i) == Some(Kind::Ann) {
        // `@interface Foo` is an annotation *type declaration*, not an annotation use.
        if text(ts, i) == "interface" && kind(ts, i + 1) == Some(Kind::Ident) {
            break;
        }
        let t = ts[i];
        let mut ann = Annotation::new(t.text, t.line);
        ann.target = t.target.map(str::to_string);
        i += 1;
        if text(ts, i) == "(" {
            let close = matching(ts, i);
            for part in split_commas(ts, i + 1, close) {
                let (name, from) = named_arg(ts, part.0, part.1);
                ann.args.push(AnnArg { name, value: ann_value(ts, from, part.1) });
            }
            i = close + 1;
        }
        out.push(ann);
    }
    (out, i)
}

/// A leading `Ident =` (Java and Kotlin) or `Ident :` names the argument.
fn named_arg(ts: &[Tok<'_>], from: usize, to: usize) -> (Option<String>, usize) {
    if to > from + 2 && kind(ts, from) == Some(Kind::Ident) && (text(ts, from + 1) == "=" || text(ts, from + 1) == ":")
    {
        (Some(text(ts, from).to_string()), from + 2)
    } else {
        (None, from)
    }
}

/// One annotation argument value.
pub fn ann_value(ts: &[Tok<'_>], from: usize, to: usize) -> AnnValue {
    if from >= to {
        return AnnValue::Expr(String::new());
    }
    if text(ts, from) == "{" {
        let close = matching(ts, from);
        if close + 1 >= to {
            let items = split_commas(ts, from + 1, close).into_iter().map(|(a, b)| ann_value(ts, a, b)).collect();
            return AnnValue::Array(items);
        }
    }
    // Kotlin's array literal: `@RequestMapping(value = ["/a", "/b"])`.
    if text(ts, from) == "[" {
        let close = matching(ts, from);
        if close + 1 >= to {
            let items = split_commas(ts, from + 1, close).into_iter().map(|(a, b)| ann_value(ts, a, b)).collect();
            return AnnValue::Array(items);
        }
    }
    // `"a" + "b"`: one path written across lines.
    if ts[from..to].iter().all(|t| matches!(t.kind, Kind::Str | Kind::Char) || t.text == "+")
        && ts[from..to].iter().any(|t| t.kind != Kind::Punct)
    {
        let mut s = String::new();
        for t in &ts[from..to] {
            if t.kind == Kind::Str || t.kind == Kind::Char {
                s.push_str(&unquote(t.text));
            }
        }
        return AnnValue::Str(s);
    }
    match ts[from].kind {
        Kind::Str | Kind::Char => AnnValue::Str(unquote(ts[from].text)),
        Kind::Num => AnnValue::Num(joined(ts, from, to)),
        Kind::Ident if ts[from..to].iter().all(|t| t.kind == Kind::Ident || t.text == ".") => {
            AnnValue::Name(joined(ts, from, to))
        }
        _ => AnnValue::Expr(spaced(ts, from, to)),
    }
}

/// `to` pulled back over the clause separators `regions` leaves inside its slice, so an
/// initializer or expression captured from a region does not end in `;`.
pub fn clause_end(ts: &[Tok<'_>], from: usize, to: usize) -> usize {
    let mut end = to;
    while end > from && matches!(text(ts, end - 1), ";" | "," | "}") {
        end -= 1;
    }
    end
}

/// Token texts with no separator: `a.b.C`.
pub fn joined(ts: &[Tok<'_>], from: usize, to: usize) -> String {
    ts[from.min(ts.len())..to.min(ts.len())].iter().map(|t| t.text).collect()
}

/// Token texts with single spaces: readable raw text for expressions.
pub fn spaced(ts: &[Tok<'_>], from: usize, to: usize) -> String {
    ts[from.min(ts.len())..to.min(ts.len())].iter().map(|t| t.text).collect::<Vec<_>>().join(" ")
}

/// Text of a token range exactly as written in the file.
pub fn slice<'a>(src: &'a str, ts: &[Tok<'_>], from: usize, to: usize) -> &'a str {
    if from >= to || ts.is_empty() {
        return "";
    }
    let start = ts.get(from).or(ts.last()).map(|t| t.start).unwrap_or(0);
    let end = ts.get(to.saturating_sub(1)).map(|t| t.end).unwrap_or(src.len());
    src.get(start.min(src.len())..end.min(src.len())).unwrap_or("")
}

/// Parameters of a signature: splits the range between the parentheses.
pub fn args(ts: &[Tok<'_>], from: usize, to: usize, kotlin: bool) -> Vec<Arg> {
    split_commas(ts, from, to).into_iter().filter(|(a, b)| b > a).map(|(a, b)| one_arg(ts, a, b, kotlin)).collect()
}

/// What may stand in front of a parameter: Java's `final`, Kotlin's binding and call-by-name
/// markers, and the visibility a constructor property carries.
const PARAM_MODS: &[&str] = &[
    "val",
    "var",
    "final",
    "in",
    "out",
    "crossinline",
    "noinline",
    "vararg",
    "private",
    "public",
    "protected",
    "internal",
];

/// One parameter, record component or constructor property.
pub fn one_arg(ts: &[Tok<'_>], from: usize, to: usize, kotlin: bool) -> Arg {
    let (anns, mut i) = annotations(ts, from);
    let mut binding = None;
    let mut vararg = false;
    while kind(ts, i) == Some(Kind::Ident) && PARAM_MODS.iter().any(|one| one == &text(ts, i)) {
        match text(ts, i) {
            "val" | "var" => binding = Some(text(ts, i).to_string()),
            "vararg" => vararg = true,
            _ => {}
        }
        i += 1;
    }
    let mut name = None;
    let mut name_at = None;
    let mut ty_at = i;
    // Kotlin writes `name: Type`; Java writes `Type name`.
    if kind(ts, i) == Some(Kind::Ident) && text(ts, i + 1) == ":" {
        name = Some(text(ts, i).to_string());
        name_at = Some(i);
        ty_at = i + 2;
    }
    let (ty, mut j) = match parse_at(ts, ty_at) {
        Some((ty, j)) => (Some(ty), j),
        None => (None, ty_at),
    };
    if text(ts, j) == "." && text(ts, j + 1) == "." && text(ts, j + 2) == "." {
        vararg = true;
        j += 3;
    }
    if name.is_none() && !kotlin && kind(ts, j) == Some(Kind::Ident) {
        name = Some(text(ts, j).to_string());
        name_at = Some(j);
        j += 1;
    }
    let default = (text(ts, j) == "=").then(|| spaced(ts, j + 1, to));
    Arg { name, name_at, ty, anns, binding, default, vararg }
}

/// Index of the `>` closing the `<` at `i`. The lexer never merges two `>` into one token,
/// so each `>` drops exactly one level.
pub fn close_angle(ts: &[Tok<'_>], i: usize) -> usize {
    if text(ts, i) != "<" {
        return i;
    }
    let mut depth = 0usize;
    let mut k = i;
    while k < ts.len() {
        let t = text(ts, k);
        if t == "<" {
            depth += 1;
        } else if t == ">" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return k;
            }
        }
        k += 1;
    }
    k.min(ts.len().saturating_sub(1))
}

/// `<T, U extends X>` at `i`: the parameter names and the index after.
pub fn type_params(ts: &[Tok<'_>], i: usize) -> Option<(Vec<String>, usize)> {
    if text(ts, i) != "<" {
        return None;
    }
    let close = close_angle(ts, i);
    let mut names = Vec::new();
    for part in split_commas(ts, i + 1, close) {
        if kind(ts, part.0) == Some(Kind::Ident) {
            names.push(text(ts, part.0).to_string());
        }
    }
    Some((names, close + 1))
}

/// A token run turned into supertypes: `A, B<C>`.
pub fn supertypes(ts: &[Tok<'_>], from: usize, to: usize, interface: bool) -> Vec<Super> {
    split_commas(ts, from, to)
        .into_iter()
        .filter_map(|(a, _b)| {
            let (ty, i) = parse_at(ts, a)?;
            let call = text(ts, i) == "(";
            Some(Super { ty, interface, call })
        })
        .collect()
}

/// Removes the comment markers and unescapes a string literal's content.
pub fn unquote(lit: &str) -> String {
    let mut body = lit;
    let triple = body.starts_with("\"\"\"");
    let quoted = body.len() > 1 && (body.starts_with('"') || body.starts_with('\'')) && body.ends_with(['"', '\'']);
    body = if triple {
        body.trim_start_matches("\"\"\"").strip_suffix("\"\"\"").unwrap_or(body)
    } else if quoted {
        &body[1..body.len() - 1]
    } else {
        body
    };
    if triple {
        return strip_text_block(body);
    }
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap_or(0)).unwrap_or('\u{fffd}'));
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Java text blocks and Kotlin raw strings: common indentation removed.
fn strip_text_block(body: &str) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let indent = lines
        .iter()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .enumerate()
        .map(|(n, l)| if n == 0 { l.trim() } else { l.get(indent.min(l.len())..).unwrap_or("").trim_end() })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a type token run could be the head of a declaration (used to reject noise).
pub fn looks_like_decl_start(ts: &[Tok<'_>], i: usize, kotlin: bool) -> bool {
    match kind(ts, i) {
        Some(Kind::Ann) => true,
        Some(Kind::Ident) => {
            let t = text(ts, i);
            if kotlin {
                return matches!(
                    t,
                    "fun" | "val" | "var" | "class" | "object" | "interface" | "companion" | "init" | "constructor"
                );
            }
            super::lexer::is_modifier(t) || super::typeexpr::looks_like_type(ts, i)
        }
        _ => false,
    }
}

/// The `Ty` of a token run, when the whole run is one type.
pub fn type_of(ts: &[Tok<'_>], from: usize, to: usize) -> Option<Ty> {
    if from >= to {
        return None;
    }
    super::typeexpr::parse_type(&ts[from..to])
}
