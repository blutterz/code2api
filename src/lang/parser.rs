//! Shared driver: lex → header → type declarations → members.
//!
//! The two grammars differ in how a member is *found*, not in what it produces: Java
//! terminates declarations with `;`, Kotlin ends them at the next declaration keyword. So
//! the class header, the body walk and the model wiring live here, and
//! [`crate::lang::java`] / [`crate::lang::kotlin`] each own their own member scan.
//!
//! A declaration that cannot be read is skipped with an [`Issue`]; the scan continues.

use super::common::{annotations, matching, slice, type_params};
use super::doc::Doc;
use super::issue::Issue;
use super::jvm::{Annotation, Arg, ClassDecl, ClassKind, EnumConst, FileModel, Member, PropDecl};
use super::lexer::{Kind, Lexed, Tok, kind, lex, text};

/// One thing found inside a body: a nested type or a member declaration.
#[derive(Debug)]
pub enum Decl {
    Class(ClassDecl),
    Member(Member),
}

/// What a grammar collects before a declaration's own keyword: its doc block, annotations
/// and modifiers. Both grammars read the same three, then hand them on as one value.
#[derive(Clone, Debug, Default)]
pub struct Lead {
    pub anns: Vec<Annotation>,
    pub mods: Vec<String>,
    pub doc: Option<Doc>,
}

impl Lead {
    pub fn new(anns: Vec<Annotation>, mods: Vec<String>, doc: Option<Doc>) -> Self {
        Self { anns, mods, doc }
    }
}

/// Tokens plus the text they came from, shared by both grammars.
pub struct Ctx<'a> {
    pub l: Lexed<'a>,
    pub src: &'a str,
    pub kotlin: bool,
}

impl<'a> Ctx<'a> {
    pub fn ts(&self) -> &[Tok<'a>] {
        &self.l.ts
    }

    /// The doc block that precedes the declaration starting at token `i`.
    pub fn doc(&self, i: usize) -> Option<Doc> {
        let raw = self.l.ts.get(i).and_then(|t| self.l.doc_of(t))?;
        Some(Doc::parse(raw))
    }

    /// Raw text of a token range, whitespace included: bodies and initializers.
    pub fn text(&self, from: usize, to: usize) -> String {
        if from >= to {
            return String::new();
        }
        slice(self.src, self.ts(), from, to).to_string()
    }
}

/// Lexes and parses one file into the declaration model.
pub fn parse(path: &str, src: &str, kotlin: bool) -> FileModel {
    let mut l = lex(src, kotlin);
    let lexer_issues = std::mem::take(&mut l.issues);
    let ctx = Ctx { l, src, kotlin };
    let (package, imports) = super::common::header(ctx.ts(), kotlin);
    let mut model = FileModel::new(path);
    model.package = package;
    model.imports = imports;
    model.kotlin = kotlin;
    let mut issues = Vec::new();
    let mut classes = Vec::new();
    let mut loose = Vec::new();
    for decl in members(&ctx, 0, ctx.ts().len(), "", &mut issues) {
        match decl {
            Decl::Class(c) => classes.push(c),
            Decl::Member(m) => loose.push(m),
        }
    }
    if kotlin && !loose.is_empty() {
        // Top-level members belong to the `FileKt` type the compiler writes, so the folder can
        // reach a file's `const val API` by the same name it is called by.
        let mut facade = ClassDecl::new(&facade(path), ClassKind::Class, 0, true);
        facade.members = loose;
        classes.push(facade);
    }
    model.classes = classes;
    model.issues = lexer_issues;
    model.issues.append(&mut issues);
    model
}

/// The type name Kotlin gives a file's top-level members: `OrderController.kt` is `OrderControllerKt`.
fn facade(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let base = file.split('.').next().unwrap_or(file);
    let mut name = String::with_capacity(base.len() + 2);
    if let Some(c) = base.chars().next() {
        name.extend(c.to_uppercase());
        name.push_str(&base[c.len_utf8()..]);
    }
    name.push_str("Kt");
    name
}

/// An empty model for a file we refused to read.
pub fn empty_model(path: &str, issues: Vec<Issue>) -> FileModel {
    FileModel::new(path).with_issues(issues)
}

/// The type keyword at `i`, and the index of the type's name.
pub fn type_kw(ts: &[Tok<'_>], i: usize) -> Option<(ClassKind, usize)> {
    if kind(ts, i) != Some(Kind::Ident) {
        return None;
    }
    let (k, name_at) = match text(ts, i) {
        "class" => (ClassKind::Class, i + 1),
        "interface" => (ClassKind::Interface, i + 1),
        "enum" if matches!(text(ts, i + 1), "class" | "object") => (ClassKind::Enum, i + 2),
        "enum" => (ClassKind::Enum, i + 1),
        "record" => (ClassKind::Record, i + 1),
        "object" => (ClassKind::Object, i + 1),
        "annotation" if matches!(text(ts, i + 1), "class" | "interface") => (ClassKind::Annotation, i + 2),
        _ => return None,
    };
    if kind(ts, name_at) != Some(Kind::Ident) {
        return None;
    }
    Some((k, name_at))
}

/// Scans a body range for declarations: Java by terminator, Kotlin by keyword.
pub fn members(ctx: &Ctx<'_>, from: usize, to: usize, parent: &str, issues: &mut Vec<Issue>) -> Vec<Decl> {
    if ctx.kotlin {
        super::kotlin::members(ctx, from, to, parent, issues)
    } else {
        super::java::members(ctx, from, to, parent, issues)
    }
}

/// Parses a type declaration named at `name_at`; returns the index after its body.
///
/// `limit` bounds the declaration so a nested type cannot read past its enclosing body.
pub fn class(
    ctx: &Ctx<'_>,
    kind: ClassKind,
    name_at: usize,
    limit: usize,
    lead: Lead,
    issues: &mut Vec<Issue>,
) -> (ClassDecl, usize) {
    let ts = ctx.ts();
    let mut class = ClassDecl::new(text(ts, name_at), kind, ts[name_at].line, ctx.kotlin);
    class.anns = lead.anns;
    class.mods = lead.mods;
    class.doc = lead.doc;
    let mut i = name_at + 1;
    if let Some((names, j)) = type_params(ts, i) {
        class.type_params = names;
        i = j;
    }
    // Kotlin primary constructor / Java record components: the parameter list right after the name.
    let ctor = if text(ts, i) == "(" {
        let open = i;
        let close = matching(ts, open).min(limit);
        i = close + 1;
        Some((open, close))
    } else {
        None
    };
    let (open, header_end) = body_or_end(ts, i, limit, ctx.kotlin);
    collect_supertypes(ctx, i, header_end, &mut class);
    components(ctx, &mut class, ctor, kind);
    let Some(open) = open else {
        if !ctx.kotlin && !matches!(kind, ClassKind::Annotation | ClassKind::Record) {
            issues.push(Issue::new(
                class.line,
                0,
                if ctx.kotlin { "kotlin.class" } else { "java.class" },
                format!("{} 没有主体", class.name),
            ));
        }
        return (class, header_end);
    };
    let close = matching(ts, open).min(limit);
    let mut start = open + 1;
    if kind == ClassKind::Enum {
        let semi = first_at_depth0(ts, start, close, &[";"]);
        enum_constants(ctx, &mut class, start, semi.unwrap_or(close));
        start = semi.map(|s| s + 1).unwrap_or(close);
    }
    let mut nested = Vec::new();
    for decl in members(ctx, start, close, &class.name, issues) {
        match decl {
            Decl::Class(c) => nested.push(c),
            Decl::Member(m) => class.members.push(m),
        }
    }
    class.nested = nested;
    if !ctx.kotlin {
        super::java::fold_beans(&mut class);
    }
    (class, close + 1)
}

/// Where a declaration's body `{` opens, and where it ends when it has none. A Kotlin class that
/// stops at its primary constructor and a Java record that stops at `;` have no body, and the next
/// declaration in the file is where such a header ends: searching past either reads the type after it
/// as this one's body.
fn body_or_end(ts: &[Tok<'_>], from: usize, to: usize, kotlin: bool) -> (Option<usize>, usize) {
    let mut depth = 0usize;
    let mut i = from;
    while i < to {
        let t = text(ts, i);
        if depth == 0 {
            if t == "{" {
                return (Some(i), i);
            }
            if t == ";" || (kotlin && super::common::looks_like_decl_start(ts, i, true)) {
                return (None, i);
            }
        }
        if matches!(t, "(" | "[" | "{") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}") {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    (None, to)
}

/// `extends`/`implements` clauses in Java, the `:` delegation list in Kotlin.
fn collect_supertypes(ctx: &Ctx<'_>, from: usize, to: usize, class: &mut ClassDecl) {
    let ts = ctx.ts();
    if ctx.kotlin {
        let Some(colon) = first_at_depth0(ts, from, to, &[":"]) else {
            return;
        };
        for part in super::common::split_commas(ts, colon + 1, to) {
            if let Some(s) = super::kotlin::supertype(ctx, part.0, part.1) {
                class.supertypes.push(s);
            }
        }
        return;
    }
    let mut i = from;
    while i < to {
        let kw = text(ts, i);
        if !matches!(kw, "extends" | "implements" | "permits" | "throws") {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < to && !matches!(text(ts, end), "extends" | "implements" | "permits" | "throws") {
            end += 1;
        }
        let interface = kw != "extends";
        class.supertypes.extend(super::common::supertypes(ts, i + 1, end, interface));
        i = end;
    }
}

/// Kotlin primary-constructor parameters and Java record components become properties.
fn components(ctx: &Ctx<'_>, class: &mut ClassDecl, ctor: Option<(usize, usize)>, kind: ClassKind) {
    let Some((open, close)) = ctor else { return };
    if !(ctx.kotlin || kind == ClassKind::Record) {
        return;
    }
    let ts = ctx.ts();
    for part in super::common::split_commas(ts, open + 1, close) {
        let arg = super::common::one_arg(ts, part.0, part.1, ctx.kotlin);
        let Some(at) = arg.name_at else { continue };
        let Some(name) = arg.name.clone() else { continue };
        let mutable = arg.binding.as_deref() == Some("var");
        let mut p = PropDecl::new(&name, ts[at].line);
        p.ty = arg.ty.clone();
        p.anns = arg.anns.clone();
        p.initializer = arg.default.clone();
        // A data class documents its components above each parameter, exactly as it documents a
        // property in the body; the reader had been dropping the one and keeping the other.
        p.doc = ctx.doc(part.0);
        p.readonly = kind == ClassKind::Record || !mutable;
        p.setter = kind != ClassKind::Record && mutable;
        p.getter = true;
        p.constructor = true;
        class.members.push(Member::Prop(p));
    }
}

/// The `A, B(1), C;` list of an enum.
fn enum_constants(ctx: &Ctx<'_>, class: &mut ClassDecl, from: usize, to: usize) {
    let ts = ctx.ts();
    for part in super::common::split_commas(ts, from, to) {
        let (anns, i) = annotations(ts, part.0);
        if kind(ts, i) != Some(Kind::Ident) {
            continue;
        }
        let mut args = Vec::new();
        if text(ts, i + 1) == "(" {
            let close = matching(ts, i + 1).min(part.1);
            let text = ctx.text(i + 2, close);
            if !text.trim().is_empty() {
                args.push(text);
            }
        }
        let name = text(ts, i).to_string();
        class.consts.push(EnumConst { name, args, anns, doc: ctx.doc(part.0), line: ts[i].line });
    }
}

/// First index in `[from, to)` holding one of `words` at bracket depth 0.
pub fn first_at_depth0(ts: &[Tok<'_>], from: usize, to: usize, words: &[&str]) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = from;
    while i < to {
        let t = text(ts, i);
        if depth == 0 && words.contains(&t) {
            return Some(i);
        }
        if matches!(t, "(" | "[" | "{") {
            depth += 1;
        } else if matches!(t, ")" | "]" | "}") {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    None
}

/// The annotation token `@interface Foo` leaves behind: `Ann("interface")` + `Ident("Foo")`.
pub fn annotation_decl(ts: &[Tok<'_>], i: usize) -> Option<usize> {
    if kind(ts, i) == Some(Kind::Ann) && text(ts, i) == "interface" && kind(ts, i + 1) == Some(Kind::Ident) {
        return Some(i + 1);
    }
    None
}

/// Builds an argument list for callers that need the raw tokens (`extends Base(@Foo X x)`).
pub fn arg_names(args: &[Arg]) -> Vec<String> {
    args.iter().filter_map(|a| a.name.clone()).collect()
}
