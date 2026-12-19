//! Annotation text folded against the project: `BASE + "/list"` becomes the path it names.
//!
//! Spring code writes routes, parameter names and defaults as constants, sometimes across files:
//!
//! ```java
//! public interface Constants { String VERSION = "/v1"; String BASE = "/api" + VERSION; }
//! @RequestMapping(Constants.BASE + "/user")
//! ```
//!
//! Folding reads the declaration and recurses into its initializer, so the route is the string the
//! server sees. Only `static final`/`const` string fields are folded, and only ones the project
//! declares — a value that cannot be folded is left for the caller to report as unresolved.

use super::classes::{Classes, Decl, Via};
use crate::lang::FileModel;
use crate::lang::common::unquote;
use crate::lang::jvm::{AnnValue, Annotation, ClassKind};

/// How many constants deep a fold may go, which also stops a declaration that references itself.
const MAX_DEPTH: usize = 8;

/// Folds string expressions against an indexed project.
pub struct Folder<'a> {
    classes: &'a Classes<'a>,
}

impl<'a> Folder<'a> {
    pub fn new(classes: &'a Classes<'a>) -> Self {
        Self { classes }
    }

    /// The class table the fold reads declarations through, for callers that also resolve names.
    pub fn classes(&self) -> &'a Classes<'a> {
        self.classes
    }

    /// Every string an annotation argument denotes: one, or the items of `{"a", SELF}`.
    pub fn strings(&self, file: &'a FileModel, enclosing: &str, ann: &Annotation, arg: &str) -> Vec<String> {
        match ann.arg(arg) {
            Some(AnnValue::Array(items)) => items.iter().filter_map(|v| self.string(file, enclosing, v)).collect(),
            Some(other) => self.string(file, enclosing, other).into_iter().collect(),
            None => Vec::new(),
        }
    }

    /// One value: a literal, a constant, or a concatenation of both.
    pub fn string(&self, file: &'a FileModel, enclosing: &str, value: &AnnValue) -> Option<String> {
        match value {
            AnnValue::Str(s) if file.kotlin => self.template(file, enclosing, s, &[]),
            AnnValue::Str(s) => Some(s.clone()),
            AnnValue::Array(items) => items.iter().find_map(|v| self.string(file, enclosing, v)),
            other => self.expr(file, enclosing, &other.raw(), &[]),
        }
    }

    /// An enum or class name kept as written (`RequestMethod.GET`), which the caller maps by name.
    pub fn name(value: &AnnValue) -> Option<String> {
        match value {
            AnnValue::Name(n) | AnnValue::Num(n) => Some(n.clone()),
            AnnValue::Expr(e) if e.chars().all(|c| c.is_alphanumeric() || "._$".contains(c)) => Some(e.clone()),
            _ => None,
        }
    }

    /// Folds one expression of constant text, e.g. a `@RequestParam(defaultValue = …)` value.
    pub fn text(&self, file: &'a FileModel, enclosing: &str, expr: &str) -> Option<String> {
        self.expr(file, enclosing, expr, &[])
    }

    /// `seen` holds the constants already being folded, so a self-referencing declaration ends the walk.
    fn expr(&self, file: &'a FileModel, enclosing: &str, expr: &str, seen: &[String]) -> Option<String> {
        if seen.len() > MAX_DEPTH {
            return None;
        }
        let mut out = String::new();
        for part in split_plus(expr) {
            out.push_str(&self.part(file, enclosing, &part, seen)?);
        }
        (!out.is_empty()).then_some(out)
    }

    fn part(&self, file: &'a FileModel, enclosing: &str, part: &str, seen: &[String]) -> Option<String> {
        let text = part.trim();
        if text.is_empty() {
            return None;
        }
        if text.starts_with('"') {
            let written = unquote(text);
            return match file.kotlin {
                true => self.template(file, enclosing, &written, seen),
                false => Some(written),
            };
        }
        if text.starts_with('{') && text.ends_with('}') {
            // An array written inline: fold its first item, which is what a route wants.
            return self.expr(file, enclosing, &text[1..text.len() - 1], seen);
        }
        if !text.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            return None;
        }
        self.constant(file, enclosing, text, seen)
    }

    /// A Kotlin string template: `"$ROOT/x"` and `"${Paths.ROOT}/{id}"` are text with holes in it.
    /// A hole the project declares is filled; one it does not stay `${…}`, which is also how a
    /// Spring placeholder is written, so the caller gets to answer it from the module config.
    fn template(&self, file: &'a FileModel, enclosing: &str, text: &str, seen: &[String]) -> Option<String> {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let hole = &rest[at + 1..];
            let (written, next) = match hole.strip_prefix('{') {
                // An unclosed `${` is not a hole we can read; keep the text as written.
                Some(inner) => match inner.find('}') {
                    Some(close) => (&inner[..close], &inner[close + 1..]),
                    None => return Some(out + &rest[at..]),
                },
                None => {
                    let end = hole.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(hole.len());
                    (&hole[..end], &hole[end..])
                }
            };
            if written.is_empty() || !written.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                out.push('$');
                rest = hole;
                continue;
            }
            out.push_str(&self.expr(file, enclosing, written, seen).unwrap_or(format!("${{{written}}}")));
            rest = next;
        }
        out.push_str(rest);
        Some(out)
    }

    /// A `static final String` field, by the name source wrote: `Constants.BASE`, or bare `BASE`.
    fn constant(&self, file: &'a FileModel, enclosing: &str, written: &str, seen: &[String]) -> Option<String> {
        let (owner, field) = match written.rsplit_once('.') {
            Some((o, f)) => (Some(o.trim()), f.trim()),
            None => (None, written.trim()),
        };
        let owner = owner.filter(|o| !o.is_empty());
        if field.is_empty() {
            return None;
        }
        let holder =
            self.holders(file, enclosing, owner).into_iter().find(|d| d.class.props().any(|p| p.name == field))?;
        let prop = holder.class.props().find(|p| p.name == field)?;
        let interface = holder.class.kind == ClassKind::Interface;
        if !constant_like(&prop.mods, interface) {
            return None;
        }
        let key = format!("{}.{field}", holder.fqn);
        if seen.contains(&key) {
            return None;
        }
        let init = prop.initializer.as_deref()?;
        let mut deeper = seen.to_vec();
        deeper.push(key);
        // The initializer is read in the scope of the file that declared it, not of the use.
        self.expr(holder.file, holder.fqn, init, &deeper)
    }

    /// Where a written constant name could live, in the order the compiler would look.
    fn holders(&self, file: &'a FileModel, enclosing: &str, owner: Option<&str>) -> Vec<Decl<'a>> {
        let mut out = Vec::new();
        if let Some(written) = owner {
            if let Some(decl) = self.owned(file, enclosing, written) {
                out.push(decl);
            }
            return out;
        }
        if let Some(outer) = self.classes.at(enclosing) {
            // A constant the enclosing type inherits is its own: `protected static final String ITEMS`.
            for decl in self.classes.supers(&outer) {
                if !out.iter().any(|d| d.fqn == decl.fqn) {
                    out.push(decl);
                }
            }
        }
        for decl in self.classes.in_file(file) {
            if !out.iter().any(|d| d.fqn == decl.fqn) {
                out.push(decl);
            }
        }
        for import in file.imports.iter().filter(|i| i.static_) {
            let owner = import.path.rsplit_once('.').map(|(o, _)| o).unwrap_or(&import.path);
            if let Some(decl) = self.classes.at(owner)
                && !out.iter().any(|d| d.fqn == decl.fqn)
            {
                out.push(decl);
            }
        }
        out
    }

    /// The type a written owner name denotes: through an import, the package, or the same file.
    fn owned(&self, file: &'a FileModel, enclosing: &str, written: &str) -> Option<Decl<'a>> {
        let r = self.classes.resolve(file, enclosing, written);
        if r.via == Via::TypeParam {
            return None;
        }
        self.classes.decl(&r)
    }
}

/// `static final` in Java, `const` in Kotlin, and any field of an interface.
fn constant_like(mods: &[String], interface: bool) -> bool {
    interface
        || mods.iter().any(|m| m == "const")
        || (mods.iter().any(|m| m == "static") && mods.iter().any(|m| m == "final"))
}

/// Splits `A + "b" + B.C` at the top-level `+`, leaving each operand intact.
fn split_plus(expr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut chars = expr.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            cur.push(c);
            match c {
                '\\' => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                }
                _ if c == q => quote = None,
                _ => {}
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            cur.push(c);
            continue;
        }
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '+' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MemorySources;
    use crate::resolve::index::Index;

    fn routes(index: &Index, path: &str, enclosing: &str, ann_name: &str) -> Vec<Vec<String>> {
        let classes = Classes::new(index);
        let fold = Folder::new(&classes);
        let file = index.model(path).unwrap();
        file.types()
            .iter()
            .flat_map(|c| c.fns())
            .filter_map(|f| f.ann(ann_name))
            .map(|a| fold.strings(file, enclosing, a, "value"))
            .collect()
    }

    fn java() -> (MemorySources, Index) {
        let mut src = MemorySources::new();
        src.add(
            "m/src/main/java/com/x/Constants.java",
            "package com.x;\npublic interface Constants { String VERSION = \"/v1\"; String BASE = \"/api\" + VERSION; }\n",
        );
        src.add(
            "m/src/main/java/com/x/UserController.java",
            "package com.x;\n\
             import com.x.Constants;\n\
             import static com.x.More.EXTRA;\n\
             public class UserController {\n\
             static final String SELF = \"/self\";\n\
             static final String FULL = Constants.BASE + SELF;\n\
             static final String SHORT = \"short\";\n\
             @RequestMapping(Constants.BASE) void a() {}\n\
             @RequestMapping(value = Constants.BASE + \"/user\", method = RequestMethod.GET) void b() {}\n\
             @RequestMapping(FULL) void c() {}\n\
             @RequestMapping({\"/one\", SELF}) void d() {}\n\
             @RequestMapping(EXTRA) void e() {}\n\
             @RequestMapping(Missing.BASE) void f() {}\n\
             }\n",
        );
        src.add(
            "m/src/main/java/com/x/More.java",
            "package com.x;\npublic class More { public static final String EXTRA = \"/more\"; }\n",
        );
        let index = Index::scan_all(&src);
        (src, index)
    }

    #[test]
    fn constants_fold_across_files_and_declarations() {
        let (_, index) = java();
        let got = routes(&index, "m/src/main/java/com/x/UserController.java", "com.x.UserController", "RequestMapping");
        assert_eq!(
            got,
            vec![
                vec!["/api/v1".to_string()],
                vec!["/api/v1/user".to_string()],
                vec!["/api/v1/self".to_string()],
                vec!["/one".to_string(), "/self".to_string()],
                vec!["/more".to_string()],
                Vec::<String>::new(),
            ],
            "an interface constant, a concatenation, a chain, an array, a static import, and one that stays unfound"
        );
    }

    #[test]
    fn an_enum_value_is_kept_as_written() {
        let (_, index) = java();
        let file = index.model("m/src/main/java/com/x/UserController.java").unwrap();
        let value = file
            .types()
            .iter()
            .flat_map(|c| c.fns())
            .find(|f| f.name == "b")
            .and_then(|f| f.ann("RequestMapping"))
            .and_then(|a| a.arg("method"))
            .cloned()
            .unwrap();
        assert_eq!(Folder::name(&value).as_deref(), Some("RequestMethod.GET"));
        assert_eq!(Folder::new(&Classes::new(&index)).string(file, "com.x.UserController", &value), None);
    }

    #[test]
    fn kotlin_const_folds_and_a_cycle_folds_nothing() {
        let mut src = MemorySources::new();
        src.add(
            "m/K.kt",
            "package p\n\
             object Paths {\n    const val ROOT = \"/root\"\n    const val A = B\n    const val B = A\n}\n\
             class K {\n    @RequestMapping(Paths.ROOT) fun a() {}\n    @RequestMapping(Paths.A) fun b() {}\n}\n",
        );
        let index = Index::scan_all(&src);
        let got = routes(&index, "m/K.kt", "p.K", "RequestMapping");
        assert_eq!(got, vec![vec!["/root".to_string()], Vec::<String>::new()]);
    }
}
