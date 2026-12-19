//! Java declarations: `;`-terminated members, bean accessors folded onto fields.

use super::common::{annotations, args, matching, regions, split_commas, type_of, type_params};
use super::doc::Doc;
use super::issue::Issue;
use super::jvm::{Annotation, ClassDecl, ClassKind, FnDecl, Member, PropDecl};
use super::lexer::{Kind, Tok, is_modifier, kind, text};
use super::parser::{Ctx, Decl, Lead, annotation_decl, class, type_kw};
use super::typeexpr::Ty;

/// Every declaration in `[from, to)`.
pub fn members(ctx: &Ctx<'_>, from: usize, to: usize, parent: &str, issues: &mut Vec<Issue>) -> Vec<Decl> {
    let mut out = Vec::new();
    for (a, b) in regions(ctx.ts(), from, to) {
        member(ctx, a, b, parent, issues, &mut out);
    }
    out
}

/// One region: a nested type, methods, fields — a `Type a, b;` region yields two members.
fn member(ctx: &Ctx<'_>, from: usize, to: usize, parent: &str, issues: &mut Vec<Issue>, out: &mut Vec<Decl>) {
    let ts = ctx.ts();
    let (anns, mut i) = annotations(ts, from);
    let mut mods = Vec::new();
    while kind(ts, i) == Some(Kind::Ident) && is_modifier(text(ts, i)) {
        mods.push(text(ts, i).to_string());
        i += 1;
    }
    let doc = ctx.doc(from);
    let lead = Lead::new(anns, mods, doc);
    let mut tp = Vec::new();
    if let Some((names, j)) = type_params(ts, i) {
        tp = names;
        i = j;
    }
    if i >= to {
        return;
    }
    if let Some((k, name_at)) = type_kw(ts, i)
        .or_else(|| annotation_decl(ts, i).map(|at| (ClassKind::Annotation, at)))
        .filter(|(_, at)| *at < to)
    {
        let (c, _) = class(ctx, k, name_at, to, lead, issues);
        out.push(Decl::Class(c));
        return;
    }
    // `static { … }` and instance initializers hold no declarations we need.
    if text(ts, i) == "{" {
        return;
    }
    match head_split(ts, i, to) {
        Head::Call(paren) => {
            if let Some(m) = method(ctx, paren, i, lead, tp, parent, to) {
                out.push(Decl::Member(m));
            }
        }
        Head::Field => {
            // The whole region, not just the head: `String BASE = "/api" + VERSION;` keeps its
            // initializer, which is what the constant folder reads.
            for m in fields(ctx, to, i, lead) {
                out.push(Decl::Member(m));
            }
        }
    }
}

/// How a declaration head continues: a parameter list, or a field terminator.
enum Head {
    /// The index of the `(`: a method, constructor or compact-constructor header.
    Call(usize),
    /// `=`, `;`, `,` or `{` came first: fields, whose initializers the region keeps.
    Field,
}

/// Angle brackets count too: `Map<String, Object> m = new HashMap<>()` must not read the
/// comma inside the generics as a declarator separator.
fn head_split(ts: &[Tok<'_>], from: usize, to: usize) -> Head {
    let mut depth = 0usize;
    let mut i = from;
    while i < to {
        let t = text(ts, i);
        if depth == 0 {
            if t == "(" {
                return Head::Call(i);
            }
            if matches!(t, "=" | ";" | "{" | ",") {
                return Head::Field;
            }
        }
        if matches!(t, "(" | "[" | "{" | "<") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}" | ">") {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    Head::Field
}

/// A method: `Ret name(params) [throws …] [; | { body }]`. Constructors are dropped.
fn method(
    ctx: &Ctx<'_>,
    paren: usize,
    head_at: usize,
    lead: Lead,
    type_params: Vec<String>,
    parent: &str,
    to: usize,
) -> Option<Member> {
    let ts = ctx.ts();
    let name_at = paren.checked_sub(1)?;
    if kind(ts, name_at) != Some(Kind::Ident) || name_at < head_at {
        return None;
    }
    let name = text(ts, name_at);
    // No tokens before the name: a constructor, which never describes an API surface.
    if name_at == head_at || name == parent {
        return None;
    }
    let mut f = FnDecl::new(name, ts[name_at].line);
    f.anns = lead.anns;
    f.mods = lead.mods;
    f.doc = lead.doc;
    f.type_params = type_params;
    f.ret = Some(if text(ts, head_at) == "void" { Ty::name("void") } else { type_of(ts, head_at, name_at)? });
    let close = matching(ts, paren).min(to);
    f.params = args(ts, paren + 1, close, false);
    let mut k = close + 1;
    if text(ts, k) == "throws" {
        let end = (k + 1..to).find(|x| matches!(text(ts, *x), ";" | "{")).unwrap_or(to);
        f.throws = split_commas(ts, k + 1, end).into_iter().map(|(a, b)| super::common::joined(ts, a, b)).collect();
        k = end;
    }
    // Interface method with a default body: `default String kind();`
    if text(ts, k) == "default" {
        f.mods.push("default".to_string());
        k += 1;
    }
    if text(ts, k) == "{" {
        let body_end = matching(ts, k).min(to);
        f.body = Some(ctx.text(k + 1, body_end));
    }
    Some(Member::Fn(f))
}

/// Fields, including `int a, b = 2;` where one head types several names.
fn fields(ctx: &Ctx<'_>, stop: usize, from: usize, lead: Lead) -> Vec<Member> {
    let ts = ctx.ts();
    let mut out: Vec<Member> = Vec::new();
    let mut shared: Option<Ty> = None;
    for (a, raw) in split_commas(ts, from, stop) {
        let b = super::common::clause_end(ts, a, raw);
        if b <= a {
            continue;
        }
        let eq = (a..b).find(|x| text(ts, *x) == "=");
        let name_end = eq.unwrap_or(b);
        let Some((name, name_at)) = last_ident(ts, a, name_end) else {
            continue;
        };
        if out.is_empty() {
            shared = type_of(ts, a, name_at);
        }
        let mut p = PropDecl::new(&name, ts[name_at].line);
        p.ty = shared.clone();
        p.mods = lead.mods.clone();
        p.anns = lead.anns.clone();
        p.doc = lead.doc.clone();
        p.readonly = p.mods.iter().any(|m| m == "final");
        // Accessor flags come from fold_beans: a field alone is not a JSON property.
        if let Some(eq) = eq {
            p.initializer = Some(super::common::spaced(ts, eq + 1, b));
        }
        out.push(Member::Prop(p));
    }
    out
}

fn last_ident(ts: &[Tok<'_>], from: usize, to: usize) -> Option<(String, usize)> {
    let i = (from..to).rev().find(|i| kind(ts, *i) == Some(Kind::Ident))?;
    Some((text(ts, i).to_string(), i))
}

/// `getX()`/`setX(v)` describe a property even with no field, and carry annotations the
/// field lacks (`@JsonProperty` on the getter, `@JsonIgnore` to drop it).
pub fn fold_beans(class: &mut ClassDecl) {
    let mut accessors: Vec<Accessor> = Vec::new();
    for f in class.fns() {
        let Some((name, is_setter)) = f.bean_name() else { continue };
        if !f.is_public() || (is_setter && f.params.len() != 1) || (!is_setter && !f.params.is_empty()) {
            continue;
        }
        accessors.push(Accessor {
            name,
            is_setter,
            ret: f.ret.clone(),
            anns: f.anns.clone(),
            doc: f.doc.clone(),
            line: f.line,
        });
    }
    for acc in accessors {
        let existing = class.members.iter_mut().find_map(|m| match m {
            Member::Prop(p) if p.name == acc.name => Some(p),
            _ => None,
        });
        if let Some(p) = existing {
            if acc.is_setter {
                p.setter = true;
                p.setter_anns.extend(acc.anns);
            } else {
                p.getter = true;
                p.ty = p.ty.clone().or(acc.ret);
                p.doc = p.doc.clone().or(acc.doc);
                p.getter_anns.extend(acc.anns);
            }
            continue;
        }
        let mut p = PropDecl::new(&acc.name, acc.line);
        p.ty = acc.ret.filter(|_| !acc.is_setter);
        p.doc = acc.doc;
        p.from_accessor = true;
        p.getter = !acc.is_setter;
        p.setter = acc.is_setter;
        if acc.is_setter {
            p.setter_anns = acc.anns;
        } else {
            p.getter_anns = acc.anns;
        }
        class.members.push(Member::Prop(p));
    }
}

struct Accessor {
    name: String,
    is_setter: bool,
    ret: Option<Ty>,
    anns: Vec<Annotation>,
    doc: Option<Doc>,
    line: u32,
}
