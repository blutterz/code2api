//! Kotlin declarations: no terminators, so a member runs until the next declaration keyword,
//! and `val x: T get() = …` binds the accessor to the property instead of losing it.

use super::common::{annotations, args, matching};
use super::issue::Issue;
use super::jvm::{ClassDecl, ClassKind, FnDecl, Member, PropDecl, Super};
use super::lexer::{Kind, Tok, is_modifier, kind, text};
use super::parser::{Ctx, Decl, Lead, class, first_at_depth0, type_kw};
use super::typeexpr::parse_at;

/// Words that begin a declaration; a line starting with one ends the previous clause.
const DECL_KW: &[&str] = &[
    "fun",
    "val",
    "var",
    "class",
    "object",
    "interface",
    "enum",
    "companion",
    "init",
    "constructor",
    "typealias",
    "annotation",
    "expect",
    "actual",
    "data",
    "value",
    "sealed",
    "internal",
    "private",
    "protected",
    "public",
    "override",
    "abstract",
    "open",
    "lateinit",
    "const",
    "external",
    "inner",
    "suspend",
    "inline",
    "operator",
    "infix",
    "tailrec",
];

/// Every declaration in `[from, to)`.
pub fn members(ctx: &Ctx<'_>, from: usize, to: usize, _parent: &str, issues: &mut Vec<Issue>) -> Vec<Decl> {
    let ts = ctx.ts();
    let mut out = Vec::new();
    let mut i = from;
    while i < to {
        let (anns, j) = annotations(ts, i);
        let mut k = j;
        let mut mods = Vec::new();
        while kind(ts, k) == Some(Kind::Ident)
            && (is_modifier(text(ts, k)) || matches!(text(ts, k), "data" | "value" | "sealed" | "inner"))
        {
            // `companion object` is one declaration, not `object` carrying a modifier.
            if text(ts, k) == "companion" && text(ts, k + 1) == "object" {
                break;
            }
            mods.push(text(ts, k).to_string());
            k += 1;
        }
        let doc = ctx.doc(i);
        let lead = Lead::new(anns, mods, doc);
        match text(ts, k) {
            "fun" => {
                let (m, next) = fun(ctx, k, to, lead);
                if let Some(m) = m {
                    out.push(Decl::Member(m));
                }
                i = next.max(k + 1);
            }
            "val" | "var" => {
                let (m, next) = property(ctx, k, to, lead);
                if let Some(m) = m {
                    out.push(Decl::Member(m));
                }
                i = next.max(k + 1);
            }
            "companion" => {
                let next = k + 1;
                if let Some(d) = companion(ctx, next, to, lead, issues) {
                    out.push(d);
                }
                // The object's own braces are where the declaration ends: reading on from `object`
                // would parse its body a second time, as members of whatever holds it.
                let open = first_at_depth0(ts, next, to, &["{"]);
                i = open.map(|o| matching(ts, o) + 1).unwrap_or(next + 1);
            }
            "init" | "constructor" => {
                let open = first_at_depth0(ts, k, to, &["{"]);
                i = open.map(|o| matching(ts, o) + 1).unwrap_or(k + 1);
            }
            "typealias" | "import" | "package" => i = end_of_clause(ts, k, to),
            "" => break,
            _ => {
                if let Some((kind, name_at)) = type_kw(ts, k) {
                    let (c, next) = class(ctx, kind, name_at, to, lead, issues);
                    out.push(Decl::Class(c));
                    i = next.max(k + 1);
                } else {
                    i = (k + 1).max(i);
                }
            }
        }
    }
    out
}

/// `companion object Name { … }` is a class; `companion object { … }` gets the conventional name.
fn companion(ctx: &Ctx<'_>, at: usize, to: usize, mut lead: Lead, issues: &mut Vec<Issue>) -> Option<Decl> {
    let ts = ctx.ts();
    lead.mods.push("companion".to_string());
    if text(ts, at) != "object" {
        return None;
    }
    if kind(ts, at + 1) == Some(Kind::Ident) {
        let (c, _) = class(ctx, ClassKind::Object, at + 1, to, lead, issues);
        return Some(Decl::Class(c));
    }
    let open = at + 1;
    if text(ts, open) != "{" {
        return None;
    }
    let close = matching(ts, open).min(to);
    let mut c = ClassDecl::new("Companion", ClassKind::Object, ts[at].line, true);
    c.anns = lead.anns;
    c.mods = lead.mods;
    c.doc = lead.doc;
    for d in super::parser::members(ctx, open + 1, close, "Companion", issues) {
        match d {
            Decl::Class(n) => c.nested.push(n),
            Decl::Member(m) => c.members.push(m),
        }
    }
    Some(Decl::Class(c))
}

/// `fun name<T>(a: A): R = expr` or `{ … }`, including extension and operator functions.
fn fun(ctx: &Ctx<'_>, at: usize, to: usize, lead: Lead) -> (Option<Member>, usize) {
    let ts = ctx.ts();
    let mut i = at + 1;
    let mut tp = Vec::new();
    if let Some((names, j)) = super::common::type_params(ts, i) {
        tp = names;
        i = j;
    }
    let Some(open) = first_at_depth0(ts, i, to, &["("]) else {
        return (None, end_of_clause(ts, at, to));
    };
    let Some(name_at) = open.checked_sub(1) else { return (None, open) };
    if kind(ts, name_at) != Some(Kind::Ident) {
        return (None, end_of_clause(ts, at, to));
    }
    let close = matching(ts, open).min(to);
    let mut f = FnDecl::new(unquote_name(text(ts, name_at)), ts[name_at].line);
    f.anns = lead.anns;
    f.mods = lead.mods;
    f.doc = lead.doc;
    f.type_params = tp;
    f.params = args(ts, open + 1, close, true);
    let mut k = close + 1;
    if text(ts, k) == ":"
        && let Some((ty, j)) = parse_at(ts, k + 1)
    {
        f.ret = Some(ty);
        k = j;
    }
    if text(ts, k) == "where" {
        k = first_at_depth0(ts, k, to, &["=", "{"]).unwrap_or(k + 1);
    }
    let next = if text(ts, k) == "{" {
        let end = matching(ts, k).min(to);
        f.body = Some(ctx.text(k + 1, end));
        end + 1
    } else if text(ts, k) == "=" {
        let end = body_end(ts, k + 1, to);
        f.body = Some(ctx.text(k + 1, end));
        end
    } else {
        // An interface member has no body: the clause stopped at its return type, and reading to the
        // end of the line would step over the declaration that follows it.
        k
    };
    (Some(Member::Fn(f)), next)
}

/// `val x: T = … get() = …` — the accessor is part of the property, never a lost member.
fn property(ctx: &Ctx<'_>, at: usize, to: usize, lead: Lead) -> (Option<Member>, usize) {
    let ts = ctx.ts();
    let readonly = text(ts, at) == "val";
    let mut i = at + 1;
    if kind(ts, i) != Some(Kind::Ident) {
        return (None, end_of_clause(ts, at, to));
    }
    let name_at = i;
    let mut p = PropDecl::new(unquote_name(text(ts, name_at)), ts[name_at].line);
    for a in lead.anns {
        match a.target.as_deref() {
            Some("get") => p.getter_anns.push(a),
            Some("set") => p.setter_anns.push(a),
            _ => p.anns.push(a),
        }
    }
    p.mods = lead.mods;
    p.doc = lead.doc;
    p.readonly = readonly;
    i += 1;
    if text(ts, i) == ":"
        && let Some((ty, j)) = parse_at(ts, i + 1)
    {
        p.ty = Some(ty);
        i = j;
    }
    // `= expr` or `by delegate`: kept as raw text for the constant folder and type fallback.
    if matches!(text(ts, i), "=" | "by") {
        let end = body_end(ts, i + 1, to);
        let value = ctx.text(i + 1, end);
        if text(ts, i) == "=" {
            p.initializer = Some(value);
        } else {
            p.initializer = Some(format!("by {value}"));
        }
        i = end;
    }
    let mut next = i;
    loop {
        let (acc_anns, j) = annotations(ts, next);
        let mut k = j;
        while kind(ts, k) == Some(Kind::Ident) && is_modifier(text(ts, k)) {
            k += 1;
        }
        match text(ts, k) {
            "get" | "set" => {
                let is_get = text(ts, k) == "get";
                let (has_body, after) = accessor_body(ctx, k + 1, to);
                if is_get {
                    p.getter = true;
                    p.getter_anns.extend(acc_anns);
                    p.getter_body = has_body;
                } else {
                    p.setter = true;
                    p.setter_anns.extend(acc_anns);
                }
                next = after.max(k + 1);
            }
            _ => break,
        }
    }
    (Some(Member::Prop(p)), next)
}

/// Body of a `get()`/`set(v)` accessor: `= expr`, `{ … }`, or a bare `private set`.
fn accessor_body(ctx: &Ctx<'_>, at: usize, to: usize) -> (Option<String>, usize) {
    let ts = ctx.ts();
    let mut i = at;
    if text(ts, i) == "(" {
        i = matching(ts, i) + 1;
    }
    if text(ts, i) == ":"
        && let Some((_, j)) = parse_at(ts, i + 1)
    {
        i = j;
    }
    if text(ts, i) == "{" {
        let end = matching(ts, i).min(to);
        return (Some(ctx.text(i + 1, end)), end + 1);
    }
    if text(ts, i) == "=" {
        let end = body_end(ts, i + 1, to);
        return (Some(ctx.text(i + 1, end)), end);
    }
    (None, i)
}

/// Where an expression stops: the next declaration, or the end of the range.
fn body_end(ts: &[Tok<'_>], from: usize, to: usize) -> usize {
    let mut depth = 0usize;
    let mut i = from;
    let mut prev_line = ts.get(i.saturating_sub(1)).map(|t| t.line).unwrap_or(0);
    while i < to {
        let t = text(ts, i);
        let newline = ts[i].line != prev_line;
        prev_line = ts[i].line;
        if depth == 0
            && i > from
            && newline
            && kind(ts, i) == Some(Kind::Ident)
            && (DECL_KW.contains(&t) || accessor_at(ts, i))
        {
            return i;
        }
        if depth == 0 && i > from && newline && kind(ts, i) == Some(Kind::Ann) {
            return i;
        }
        if matches!(t, "(" | "[" | "{") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}") {
            if depth == 0 {
                return i;
            }
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    to
}

/// The rest of a one-line clause (`typealias X = Y`): stops at the next line.
fn end_of_clause(ts: &[Tok<'_>], at: usize, to: usize) -> usize {
    let line = ts.get(at).map(|t| t.line).unwrap_or(0);
    let mut i = at;
    while i < to && ts[i].line == line {
        i += 1;
    }
    i.max(at + 1)
}

/// `Base()`/`Ifaced`/`X by d` in a Kotlin `:` list.
pub fn supertype(ctx: &Ctx<'_>, from: usize, to: usize) -> Option<Super> {
    let ts = ctx.ts();
    let (anns, i) = annotations(ts, from);
    let _ = anns;
    if matches!(text(ts, i), "super" | "this") || i >= to {
        return None;
    }
    let (ty, j) = parse_at(ts, i)?;
    let call = text(ts, j) == "(";
    Some(Super { ty, interface: !call, call })
}

/// `get()`/`set(v)` on their own line: part of the property above, not a new declaration.
fn accessor_at(ts: &[Tok<'_>], i: usize) -> bool {
    matches!(text(ts, i), "get" | "set") && text(ts, i + 1) == "("
}

/// A name written in backticks: Kotlin allows `` `if` `` for reserved words.
fn unquote_name(word: &str) -> &str {
    word.trim_matches('`')
}
