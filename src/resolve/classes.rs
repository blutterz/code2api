//! A written type name, resolved to the type it means.
//!
//! The ladder runs cheap first and stops at the first answer: the name as written, the file's own
//! imports, its package, the enclosing type's nested declarations, star imports, a name only one
//! type in the project declares, then the built-in table. The language server is never asked here,
//! so every resolution is something a reader can check from the source alone.
//!
//! A name only the built-in table knows (`java.util.List`) has no project file: the caller maps it
//! by name and must not report it as a missing type.

use super::index::Index;
use crate::lang::FileModel;
use crate::lang::Member;
use crate::lang::jvm::ClassDecl;

/// How a name was resolved, which is also how far to trust it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The dotted name as written is a project type.
    Written,
    /// An import brought the name into scope.
    Import,
    /// A nested type reached through its outer: `Order.Item`.
    Nested,
    /// An import ending in `.*`, or one of Kotlin's implicit imports.
    Wildcard,
    /// A type nested in a type declared in the same file.
    SameFile,
    /// The file's own package.
    Package,
    /// The only type in the project with this simple name.
    Unique,
    /// A type parameter of the enclosing declaration (`T`, `R`).
    TypeParam,
    /// A JDK or Kotlin type: no file, mapped by name.
    Builtin,
    /// Nothing matched. `fqn` keeps the name as written so a report can show it.
    Unresolved,
}

/// What a written name means. `via` is the authority, not `fqn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// Dotted name, nested types joined with `.`.
    pub fqn: String,
    pub via: Via,
}

impl Resolution {
    pub fn unresolved(&self) -> bool {
        self.via == Via::Unresolved
    }

    /// A name to show: what was resolved, or what was written.
    pub fn display(&self, written: &str) -> String {
        if self.fqn.is_empty() { base(written).to_string() } else { self.fqn.clone() }
    }
}

/// A declaration with the file that declared it and the name the index knows it by.
#[derive(Clone, Copy, Debug)]
pub struct Decl<'a> {
    pub file: &'a FileModel,
    pub class: &'a ClassDecl,
    /// Dotted name, `com.acme.Order.Item` for a nested type.
    pub fqn: &'a str,
}

/// The project's type names, read from an [`Index`].
pub struct Classes<'a> {
    index: &'a Index,
}

impl<'a> Classes<'a> {
    pub fn new(index: &'a Index) -> Self {
        Self { index }
    }

    /// Resolves `written` as used inside `file`. `enclosing` is the fully qualified name of the
    /// declaration the name was written in, which puts its nested types and type parameters in scope.
    pub fn resolve(&self, file: &FileModel, enclosing: &str, written: &str) -> Resolution {
        let name = base(written);
        let mut unresolved = Resolution { fqn: name.to_string(), via: Via::Unresolved };
        if name.is_empty() {
            unresolved.fqn.clear();
            return unresolved;
        }
        let head = name.split('.').next().unwrap_or(name);
        let rest = &name[head.len()..];

        // The name already says everything, and the project agrees.
        if name.contains('.') && self.index.type_of(name).is_some() {
            return Resolution { fqn: name.to_string(), via: Via::Written };
        }
        // A platform name written in full is taken at face value: mapped by name, no file to read.
        if name.contains('.') && known(name) {
            return Resolution { fqn: name.to_string(), via: Via::Builtin };
        }
        if self.is_type_param(file, enclosing, head) {
            return Resolution { fqn: name.to_string(), via: Via::TypeParam };
        }

        // An import names the head, alias included; anything after it reaches into that type.
        if let Some(import) = file.get_import(head)
            && !import.wildcard
        {
            return Resolution {
                fqn: format!("{}{rest}", import.path),
                via: if rest.is_empty() { Via::Import } else { Via::Nested },
            };
        }

        // Then what needs no import at all: the package, the enclosing type, the same file.
        for (candidate, via) in locals(file, enclosing, name) {
            if self.index.type_of(&candidate).is_some() {
                return Resolution { fqn: candidate, via };
            }
        }

        for import in file.imports.iter().filter(|i| i.wildcard) {
            let candidate = format!("{}.{name}", import.path);
            if self.index.type_of(&candidate).is_some() {
                return Resolution { fqn: candidate, via: Via::Wildcard };
            }
        }
        if file.kotlin {
            for pkg in KOTLIN_DEFAULTS {
                let candidate = format!("{pkg}.{name}");
                if self.index.type_of(&candidate).is_some() {
                    return Resolution { fqn: candidate, via: Via::Wildcard };
                }
            }
        }

        let simple = name.rsplit('.').next().unwrap_or(name);
        if let Some(fqn) = self.unique(simple) {
            return Resolution { fqn, via: Via::Unique };
        }
        if let Some(fqn) = builtin(name) {
            return Resolution { fqn: fqn.to_string(), via: Via::Builtin };
        }
        // A class the project only depends on, written out in full: nothing maps it and no source is
        // on disk, but its name is already the answer — a page type from a jar keeps its shape.
        if name.contains('.') {
            return Resolution { fqn: name.to_string(), via: Via::Written };
        }
        unresolved
    }

    /// The declaration a resolution points at, when a project file holds it.
    pub fn decl(&self, r: &Resolution) -> Option<Decl<'a>> {
        self.at(&r.fqn)
    }

    /// The declaration behind a fully qualified name.
    pub fn at(&self, fqn: &str) -> Option<Decl<'a>> {
        let ty = self.index.type_of(fqn)?;
        Some(Decl { file: self.index.file(ty)?, class: self.index.decl(ty)?, fqn: &ty.fqn })
    }

    /// Every type one file declares, nested types included.
    pub fn in_file(&self, file: &'a FileModel) -> Vec<Decl<'a>> {
        self.index
            .types()
            .iter()
            .filter(|t| t.path == file.path)
            .filter_map(|t| Some(Decl { file, class: self.index.decl(t)?, fqn: &t.fqn }))
            .collect()
    }

    /// The type and everything it inherits, nearest first. A type that is its own ancestor —
    /// source that does not compile — is still visited once only.
    pub fn supers(&self, start: &Decl<'a>) -> Vec<Decl<'a>> {
        let mut out = vec![*start];
        let mut seen = vec![start.fqn.to_string()];
        let mut at = 0;
        while at < out.len() {
            let here = out[at];
            for super_ty in &here.class.supertypes {
                let written = super_ty.ty.display();
                let r = self.resolve(here.file, here.fqn, &written);
                if r.via == Via::TypeParam {
                    // `extends Base<T>`: a type variable is not a supertype to walk.
                    continue;
                }
                let Some(decl) = self.decl(&r) else { continue };
                if seen.iter().any(|s| s == decl.fqn) {
                    continue;
                }
                seen.push(decl.fqn.to_string());
                out.push(decl);
            }
            at += 1;
        }
        out
    }

    /// Type parameters declared by the enclosing type, or by a method of the file.
    fn is_type_param(&self, file: &FileModel, enclosing: &str, head: &str) -> bool {
        for here in self.in_file(file) {
            let in_scope = here.fqn == enclosing || enclosing.starts_with(&format!("{}.", here.fqn));
            if !in_scope {
                continue;
            }
            if here.class.type_params.iter().any(|p| p == head) {
                return true;
            }
            for member in &here.class.members {
                if let Member::Fn(f) = member
                    && f.type_params.iter().any(|p| p == head)
                {
                    return true;
                }
            }
        }
        false
    }

    /// The one project type with this simple name, when there is exactly one. A nested type
    /// (`EnumPattern.List`, the container of a `@Repeatable` annotation) does not qualify: source
    /// writing the bare name means the platform type, not one reached through an outer class.
    fn unique(&self, simple: &str) -> Option<String> {
        let mut found = self.index.by_name(simple).filter(|t| t.chain.len() == 1);
        let first = found.next()?;
        if found.next().is_some() {
            return None;
        }
        Some(first.fqn.clone())
    }

    /// `import static com.x.Constants.PATH` brings `PATH` in from `com.x.Constants`.
    pub fn static_owner(file: &FileModel, member: &str) -> Option<String> {
        let tail = format!(".{member}");
        file.imports
            .iter()
            .find(|i| i.static_ && i.path.ends_with(&tail))
            .map(|i| i.path[..i.path.len() - tail.len()].to_string())
    }
}

/// Names in scope without an import, in the order Java and Kotlin prefer them.
fn locals(file: &FileModel, enclosing: &str, name: &str) -> Vec<(String, Via)> {
    let mut out = Vec::new();
    if !file.package.is_empty() {
        out.push((format!("{}.{name}", file.package), Via::Package));
    }
    if !enclosing.is_empty() {
        out.push((format!("{enclosing}.{name}"), Via::Nested));
    }
    for class in &file.classes {
        out.push((format!("{}.{name}", qualified_in(&file.package, class)), Via::SameFile));
    }
    out
}

/// A declaration's own name, qualified the way the index qualifies it.
///
/// A nested type is qualified through its parent, so the caller passes the chain it walked here.
pub fn qualified_in(package: &str, class: &ClassDecl) -> String {
    let mut fqn = package.to_string();
    if !fqn.is_empty() {
        fqn.push('.');
    }
    fqn.push_str(&class.name);
    fqn
}

/// The name in scope, with generics, nullability and array brackets removed.
pub fn base(written: &str) -> &str {
    let mut name = written.trim();
    if let Some(i) = name.find('<') {
        name = &name[..i];
    }
    while name.ends_with("[]") {
        name = &name[..name.len() - 2];
    }
    name.trim_end_matches(['?', ' ', '.'])
}

/// Types the JDK and the Kotlin standard library provide, so a resolution can end honestly. Only
/// the names a controller signature commonly uses are listed; the schema layer maps these by name.
const BUILTIN: &[(&str, &str)] = &[
    ("String", "java.lang.String"),
    ("CharSequence", "java.lang.CharSequence"),
    ("Object", "java.lang.Object"),
    ("Boolean", "java.lang.Boolean"),
    ("Byte", "java.lang.Byte"),
    ("Short", "java.lang.Short"),
    ("Integer", "java.lang.Integer"),
    ("Long", "java.lang.Long"),
    ("Float", "java.lang.Float"),
    ("Double", "java.lang.Double"),
    ("Character", "java.lang.Character"),
    ("Number", "java.lang.Number"),
    ("Enum", "java.lang.Enum"),
    ("Void", "java.lang.Void"),
    ("Comparable", "java.lang.Comparable"),
    ("Serializable", "java.io.Serializable"),
    ("Properties", "java.util.Properties"),
    ("Timestamp", "java.sql.Timestamp"),
    ("Throwable", "java.lang.Throwable"),
    ("Exception", "java.lang.Exception"),
    ("BigInteger", "java.math.BigInteger"),
    ("BigDecimal", "java.math.BigDecimal"),
    ("UUID", "java.util.UUID"),
    ("Date", "java.util.Date"),
    ("List", "java.util.List"),
    ("ArrayList", "java.util.ArrayList"),
    ("LinkedList", "java.util.LinkedList"),
    ("Set", "java.util.Set"),
    ("HashSet", "java.util.HashSet"),
    ("SortedSet", "java.util.SortedSet"),
    ("NavigableSet", "java.util.NavigableSet"),
    ("Map", "java.util.Map"),
    ("HashMap", "java.util.HashMap"),
    ("LinkedHashMap", "java.util.LinkedHashMap"),
    ("SortedMap", "java.util.SortedMap"),
    ("Collection", "java.util.Collection"),
    ("Iterable", "java.lang.Iterable"),
    ("Optional", "java.util.Optional"),
    ("LocalDate", "java.time.LocalDate"),
    ("LocalTime", "java.time.LocalTime"),
    ("LocalDateTime", "java.time.LocalDateTime"),
    ("ZonedDateTime", "java.time.ZonedDateTime"),
    ("OffsetDateTime", "java.time.OffsetDateTime"),
    ("Instant", "java.time.Instant"),
    ("Duration", "java.time.Duration"),
    ("Period", "java.time.Period"),
    ("Page", "org.springframework.data.domain.Page"),
    ("IPage", "com.baomidou.mybatisplus.core.metadata.IPage"),
    ("MultipartFile", "org.springframework.web.multipart.MultipartFile"),
    ("Mono", "reactor.core.publisher.Mono"),
    ("Flux", "reactor.core.publisher.Flux"),
    // Kotlin spellings with no Java twin.
    ("Int", "kotlin.Int"),
    ("Char", "kotlin.Char"),
    ("Any", "kotlin.Any"),
    ("Unit", "kotlin.Unit"),
    ("Nothing", "kotlin.Nothing"),
    ("Array", "kotlin.Array"),
    ("MutableList", "kotlin.collections.MutableList"),
    ("MutableMap", "kotlin.collections.MutableMap"),
    ("MutableSet", "kotlin.collections.MutableSet"),
    ("Pair", "kotlin.Pair"),
    ("Triple", "kotlin.Triple"),
    ("Regex", "kotlin.text.Regex"),
];

/// Java primitives, kept under the name source writes: the schema layer maps them by that.
const PRIMITIVES: &[&str] = &["int", "long", "short", "byte", "float", "double", "boolean", "char", "void"];

/// The names that mean one value rather than an object. Dates, `UUID` and the rest arrive in a
/// request as text, so a handler argument of one of these is a parameter, not a model.
const SCALARS: &[&str] = &[
    "boolean",
    "byte",
    "short",
    "int",
    "long",
    "float",
    "double",
    "char",
    "Boolean",
    "Byte",
    "Short",
    "Integer",
    "Long",
    "Float",
    "Double",
    "Character",
    "Number",
    "String",
    "CharSequence",
    "BigDecimal",
    "BigInteger",
    "UUID",
    "URI",
    "URL",
    "Date",
    "Time",
    "Timestamp",
    "LocalDate",
    "LocalTime",
    "LocalDateTime",
    "OffsetDateTime",
    "ZonedDateTime",
    "Instant",
    "Duration",
    "Period",
    "Int",
    "Char",
];

/// Kotlin's implicit imports, tried after the project's own package.
const KOTLIN_DEFAULTS: &[&str] = &["kotlin", "kotlin.collections", "kotlin.text", "java.lang", "java.util"];

/// The fully qualified name of a library type written by its simple name. A dotted name is
/// handled by [`Classes::resolve`], which has the index to ask.
pub fn builtin(written: &str) -> Option<&'static str> {
    let name = base(written);
    if name.is_empty() || name.contains('.') {
        return None;
    }
    if let Some(primitive) = PRIMITIVES.iter().copied().find(|p| *p == name) {
        return Some(primitive);
    }
    BUILTIN.iter().find(|(s, _)| *s == name).map(|(_, f)| *f)
}

/// Whether a written type carries one value: what decides between a query parameter and a model
/// object when a handler argument has no annotation to say.
pub fn scalar(written: &str) -> bool {
    let name = base(written);
    let last = name.rsplit('.').next().unwrap_or(name);
    PRIMITIVES.iter().chain(SCALARS).any(|s| *s == name || *s == last)
}

/// Whether a dotted name belongs to a platform library rather than to the project.
pub fn known(fqn: &str) -> bool {
    ["java.", "javax.", "jakarta.", "kotlin.", "scala."].iter().any(|p| fqn.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MemorySources;
    use crate::resolve::index::Index;

    fn build(files: &[(&str, &str)]) -> Index {
        let mut src = MemorySources::new();
        for (p, t) in files {
            src.add(p, t);
        }
        Index::scan_all(&src)
    }

    fn fixture() -> Index {
        build(&[
            (
                "a/src/main/java/com/acme/Order.java",
                "package com.acme;\n\
                 import com.acme.user.User;\n\
                 import com.acme.geo.*;\n\
                 public class Order<T> {}\n",
            ),
            (
                "a/src/main/java/com/acme/user/User.java",
                "package com.acme.user;\npublic class User { public static class Address {} }\n",
            ),
            ("a/src/main/java/com/acme/other/User.java", "package com.acme.other;\npublic class User {}\n"),
            ("a/src/main/java/com/acme/geo/Point.java", "package com.acme.geo;\npublic class Point {}\n"),
            ("a/src/main/java/com/acme/Line.java", "package com.acme;\npublic class Line {}\n"),
            (
                "a/src/main/java/com/acme/Wrapper.kt",
                "package com.acme\n\
                 import com.acme.user.User as Person\n\
                 import com.acme.other.Line\n\
                 class Wrapper\n",
            ),
        ])
    }

    #[test]
    fn imports_beat_the_package_and_ambiguity_is_not_guessed() {
        let index = fixture();
        let cls = Classes::new(&index);
        let file = index.model("a/src/main/java/com/acme/Order.java").unwrap();
        assert_eq!(
            cls.resolve(file, "com.acme.Order", "User").fqn,
            "com.acme.user.User",
            "a single-type import shadows the same-package type of that name"
        );
        assert_eq!(cls.resolve(file, "com.acme.Order", "com.acme.user.User").via, Via::Written);
        assert_eq!(cls.resolve(file, "com.acme.Order", "Point").via, Via::Wildcard);
        assert_eq!(cls.resolve(file, "com.acme.Order", "Line").via, Via::Package);
        assert_eq!(cls.resolve(file, "com.acme.Order", "T").via, Via::TypeParam);
        let nope = cls.resolve(file, "com.acme.Order", "Nope");
        assert_eq!((nope.via, nope.display("Nope")), (Via::Unresolved, "Nope".to_string()));
    }

    #[test]
    fn a_nested_container_does_not_steal_a_builtin_name() {
        let index = build(&[
            (
                "a/src/main/java/org/v/EnumPattern.java",
                "package org.v;\n\
                 public @interface EnumPattern {\n\
                 \x20   @interface List { EnumPattern[] value(); }\n\
                 }\n",
            ),
            ("a/src/main/java/org/v/Report.java", "package org.v;\npublic class Report { private List<Long> ids; }\n"),
            ("a/src/main/kotlin/org/v/Bo.kt", "package org.v\n\nvar names: List<String> = emptyList()\n"),
        ]);
        let cls = Classes::new(&index);
        let report = index.model("a/src/main/java/org/v/Report.java").unwrap();
        let r = cls.resolve(report, "org.v.Report", "List<Long>");
        assert_eq!(
            (r.fqn.as_str(), r.via),
            ("java.util.List", Via::Builtin),
            "the one project type named List is nested in an annotation: the bare name still means the platform list"
        );
        let bo = index.model("a/src/main/kotlin/org/v/Bo.kt").unwrap();
        assert_eq!(cls.resolve(bo, "org.v.Bo", "List<String>").fqn, "java.util.List");
        let outer = index.model("a/src/main/java/org/v/EnumPattern.java").unwrap();
        assert_eq!(
            cls.resolve(outer, "org.v.EnumPattern", "List").fqn,
            "org.v.EnumPattern.List",
            "inside its outer, the container is still the one in scope"
        );
    }

    #[test]
    fn nested_types_and_aliases() {
        let index = fixture();
        let cls = Classes::new(&index);
        let order = index.model("a/src/main/java/com/acme/Order.java").unwrap();
        let r = cls.resolve(order, "com.acme.user.User", "Address");
        assert_eq!((r.fqn.as_str(), r.via), ("com.acme.user.User.Address", Via::Nested));
        let user = index.model("a/src/main/java/com/acme/user/User.java").unwrap();
        assert_eq!(
            cls.resolve(user, "com.acme.user.User", "Address").fqn,
            "com.acme.user.User.Address",
            "a nested class is in scope inside its own outer"
        );
        assert_eq!(cls.resolve(user, "com.acme.user.User", "Address").via, Via::Nested);
        assert_eq!(
            cls.resolve(order, "", "com.acme.user.User.Address").via,
            Via::Written,
            "a nested type written by its whole dotted name"
        );
        let wrapper = index.model("a/src/main/java/com/acme/Wrapper.kt").unwrap();
        assert_eq!(
            cls.resolve(wrapper, "com.acme.Wrapper", "Person").fqn,
            "com.acme.user.User",
            "the Kotlin alias is the name in scope"
        );
        assert_eq!(
            cls.resolve(wrapper, "com.acme.Wrapper", "Line").fqn,
            "com.acme.other.Line",
            "inside the file's own package, the explicit import still wins"
        );
    }

    #[test]
    fn a_lone_name_in_the_project_is_enough() {
        let index = fixture();
        let cls = Classes::new(&index);
        let file = index.model("a/src/main/java/com/acme/geo/Point.java").unwrap();
        assert_eq!(cls.resolve(file, "com.acme.geo.Point", "Line").via, Via::Unique);
        assert_eq!(cls.resolve(file, "com.acme.geo.Point", "User").via, Via::Unresolved, "two of them");
    }

    #[test]
    fn library_names_resolve_without_a_file() {
        let index = fixture();
        let cls = Classes::new(&index);
        let file = index.model("a/src/main/java/com/acme/Order.java").unwrap();
        let list = cls.resolve(file, "com.acme.Order", "java.util.List<String>");
        assert_eq!((list.fqn.as_str(), list.via), ("java.util.List", Via::Builtin));
        assert_eq!(cls.resolve(file, "com.acme.Order", "List").fqn, "java.util.List");
        assert_eq!(cls.resolve(file, "com.acme.Order", "Long").fqn, "java.lang.Long");
        assert_eq!(cls.resolve(file, "com.acme.Order", "BigDecimal").fqn, "java.math.BigDecimal");
        assert_eq!(cls.resolve(file, "com.acme.Order", "int").fqn, "int");
        assert!(cls.decl(&list).is_none(), "a built-in has no project file");
        let third = cls.resolve(file, "com.acme.Order", "com.thirdparty.Api");
        assert_eq!((third.via, third.fqn.as_str()), (Via::Written, "com.thirdparty.Api"));
        assert!(cls.decl(&third).is_none(), "a name written in full is its own answer, source or not");
    }

    #[test]
    fn inheritance_is_walked_once_and_in_order() {
        let index = build(&[
            ("m/A.java", "package p;\npublic class A extends B implements C {}\n"),
            ("m/B.java", "package p;\npublic class B extends D {}\n"),
            ("m/C.java", "package p;\npublic interface C extends D {}\n"),
            ("m/D.java", "package p;\npublic class D extends B {}\n"),
        ]);
        let cls = Classes::new(&index);
        let a = cls.at("p.A").unwrap();
        let names: Vec<&str> = cls.supers(&a).iter().map(|d| d.class.name.as_str()).collect();
        assert_eq!(names, vec!["A", "B", "C", "D"], "nearest first, the cycle walked once");
    }

    #[test]
    fn static_imports_reach_the_class_that_holds_them() {
        let index = build(&[("m/A.java", "package p;\nimport static com.x.Constants.PATH;\npublic class A {}\n")]);
        let file = index.model("m/A.java").unwrap();
        assert_eq!(Classes::static_owner(file, "PATH").as_deref(), Some("com.x.Constants"));
        assert_eq!(Classes::static_owner(file, "OTHER"), None);
    }
}
