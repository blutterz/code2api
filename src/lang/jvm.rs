//! The declaration model both grammars produce, plus the doc text attached to it.
//!
//! Everything owns `String`s: the model outlives the source buffer and is cached per file,
//! so nothing here borrows the text it was parsed from.

use super::doc::Doc;
use super::issue::Issue;
use super::typeexpr::Ty;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    /// Kotlin `object` / `companion object`.
    Object,
}

impl ClassKind {
    /// Types whose fields become schema properties.
    pub fn is_data(self) -> bool {
        matches!(self, ClassKind::Class | ClassKind::Record | ClassKind::Enum)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileModel {
    pub path: String,
    pub package: String,
    pub imports: Vec<Import>,
    pub classes: Vec<ClassDecl>,
    pub issues: Vec<Issue>,
    pub kotlin: bool,
}

impl FileModel {
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            package: String::new(),
            imports: Vec::new(),
            classes: Vec::new(),
            issues: Vec::new(),
            kotlin: false,
        }
    }

    pub fn with_issues(mut self, issues: Vec<Issue>) -> Self {
        self.issues = issues;
        self
    }

    /// Every declared type in the file, outermost first, nested types after their parent.
    pub fn types(&self) -> Vec<&ClassDecl> {
        fn walk<'a>(c: &'a ClassDecl, out: &mut Vec<&'a ClassDecl>) {
            out.push(c);
            for n in &c.nested {
                walk(n, out);
            }
        }
        let mut out = Vec::new();
        for c in &self.classes {
            walk(c, &mut out);
        }
        out
    }

    pub fn get_import(&self, simple: &str) -> Option<&Import> {
        self.imports.iter().find(|i| i.simple() == simple)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// Dotted path as written, without a trailing `.*`.
    pub path: String,
    pub wildcard: bool,
    pub static_: bool,
    /// Kotlin `import a.b.C as D`.
    pub alias: Option<String>,
}

impl Import {
    /// The name this import brings into scope: the alias when there is one.
    pub fn simple(&self) -> &str {
        if self.wildcard {
            ""
        } else if let Some(alias) = &self.alias {
            alias
        } else {
            self.path.rsplit('.').next().unwrap_or(&self.path)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    /// Dotted name as written, without `@` and without a use-site target.
    pub name: String,
    /// Kotlin use-site target: `get`, `field`, `param`, …
    pub target: Option<String>,
    pub args: Vec<AnnArg>,
    pub line: u32,
}

impl Annotation {
    pub fn new(name: &str, line: u32) -> Self {
        Self { name: name.to_string(), target: None, args: Vec::new(), line }
    }

    /// Last dotted segment: `@ResponseBody` and `@org.springframework.web.bind.annotation.ResponseBody` match.
    pub fn simple(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }

    pub fn is(&self, name: &str) -> bool {
        self.simple() == name
    }

    /// True for `@Ann` and `@Ann(...)` with no arguments.
    pub fn bare(&self) -> bool {
        self.args.is_empty()
    }

    /// The `value`/`name` argument, which Java also writes positionally.
    pub fn value(&self) -> Option<&AnnValue> {
        self.args.iter().find(|a| a.name.is_none()).map(|a| &a.value)
    }

    /// A named argument; `value` and `name` also match the single unnamed one.
    pub fn arg(&self, name: &str) -> Option<&AnnValue> {
        if let Some(a) = self.args.iter().find(|a| a.name.as_deref() == Some(name)) {
            return Some(&a.value);
        }
        if matches!(name, "value" | "name") {
            return self.value();
        }
        None
    }

    pub fn str_arg(&self, name: &str) -> Option<String> {
        self.arg(name).and_then(|v| v.as_string())
    }

    /// The argument as a list: `{"a", "b"}` and a lone `"a"` both yield one or more items.
    pub fn list_arg(&self, name: &str) -> Vec<String> {
        self.arg(name).map(|v| v.as_strings()).unwrap_or_default()
    }

    pub fn bool_arg(&self, name: &str) -> Option<bool> {
        let text = match self.arg(name)? {
            AnnValue::Name(n) => n,
            other => &other.raw(),
        };
        match text.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnArg {
    pub name: Option<String>,
    pub value: AnnValue,
}

/// An annotation argument, kept close to the source: resolution of constants and
/// enums happens later, against the project index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnValue {
    /// A string literal with its quotes removed and escapes left as written.
    Str(String),
    /// `RequestMethod.GET`, `true`, `Foo.class`, `SomeEnum.X` — a name, possibly dotted.
    Name(String),
    /// A number or char literal.
    Num(String),
    Array(Vec<AnnValue>),
    /// Anything else (calls, concatenations): raw text, for the constant folder.
    Expr(String),
}

impl AnnValue {
    pub fn as_string(&self) -> Option<String> {
        match self {
            AnnValue::Str(s) => Some(s.clone()),
            _ => None,
        }
    }

    pub fn as_strings(&self) -> Vec<String> {
        match self {
            AnnValue::Str(s) => vec![s.clone()],
            AnnValue::Array(items) => items.iter().filter_map(|v| v.as_string()).collect(),
            _ => Vec::new(),
        }
    }

    /// Text used when the value is a name or an expression (`RequestMethod.GET`).
    pub fn raw(&self) -> String {
        match self {
            AnnValue::Str(s) => format!("\"{s}\""),
            AnnValue::Name(n) | AnnValue::Num(n) => n.clone(),
            AnnValue::Array(items) => format!("{{{}}}", items.iter().map(AnnValue::raw).collect::<Vec<_>>().join(",")),
            AnnValue::Expr(e) => e.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassDecl {
    pub name: String,
    pub kind: ClassKind,
    pub mods: Vec<String>,
    pub type_params: Vec<String>,
    pub supertypes: Vec<Super>,
    pub anns: Vec<Annotation>,
    /// Parsed `Javadoc`/`KDoc`, when the declaration has one.
    pub doc: Option<Doc>,
    pub members: Vec<Member>,
    pub nested: Vec<ClassDecl>,
    /// Java enum constants (and their constructor arguments), in declaration order.
    pub consts: Vec<EnumConst>,
    pub line: u32,
    pub kotlin: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumConst {
    pub name: String,
    /// Raw argument text: `SUCCESS.getCode()` reaches the constant folder.
    pub args: Vec<String>,
    pub anns: Vec<Annotation>,
    pub doc: Option<Doc>,
    pub line: u32,
}

impl EnumConst {
    /// Doc summary of the constant: the enum value's label.
    pub fn summary(&self) -> Option<&str> {
        self.doc.as_ref().map(|d| d.summary.as_str()).filter(|s| !s.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Super {
    pub ty: Ty,
    /// Java `implements`/Kotlin supertype list rather than `extends`.
    pub interface: bool,
    /// Java enum constant list, Kotlin constructor arguments: `Base("x")`.
    pub call: bool,
}

impl ClassDecl {
    pub fn new(name: &str, kind: ClassKind, line: u32, kotlin: bool) -> Self {
        Self {
            name: name.to_string(),
            kind,
            mods: Vec::new(),
            type_params: Vec::new(),
            supertypes: Vec::new(),
            anns: Vec::new(),
            doc: None,
            members: Vec::new(),
            nested: Vec::new(),
            consts: Vec::new(),
            line,
            kotlin,
        }
    }

    pub fn has_ann(&self, name: &str) -> bool {
        self.anns.iter().any(|a| a.is(name))
    }

    pub fn ann(&self, name: &str) -> Option<&Annotation> {
        self.anns.iter().find(|a| a.is(name))
    }

    /// First doc line: the OpenAPI `summary`.
    pub fn summary(&self) -> Option<&str> {
        self.doc.as_ref().map(|d| d.summary.as_str()).filter(|s| !s.is_empty())
    }

    /// Full doc text: the OpenAPI `description`.
    pub fn describe(&self) -> String {
        self.doc.as_ref().map(|d| d.describe()).unwrap_or_default()
    }

    /// `@ignore` in the doc comment: the type stays out of the document.
    pub fn is_ignored(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.ignored())
    }

    pub fn is_abstract(&self) -> bool {
        self.mods.iter().any(|m| m == "abstract") || self.kind == ClassKind::Interface
    }

    /// Properties declared by this type, fields and accessors unified.
    pub fn props(&self) -> impl Iterator<Item = &PropDecl> {
        self.members.iter().filter_map(|m| match m {
            Member::Prop(p) => Some(p),
            Member::Fn(_) => None,
        })
    }

    pub fn fns(&self) -> impl Iterator<Item = &FnDecl> {
        self.members.iter().filter_map(|m| match m {
            Member::Fn(f) => Some(f),
            Member::Prop(_) => None,
        })
    }

    pub fn is_public(&self) -> bool {
        self.mods.iter().any(|m| m == "public" || m == "internal")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Member {
    Fn(FnDecl),
    Prop(PropDecl),
}

impl Member {
    pub fn line(&self) -> u32 {
        match self {
            Member::Fn(f) => f.line,
            Member::Prop(p) => p.line,
        }
    }

    pub fn anns(&self) -> &[Annotation] {
        match self {
            Member::Fn(f) => &f.anns,
            Member::Prop(p) => &p.anns,
        }
    }

    pub fn mods(&self) -> &[String] {
        match self {
            Member::Fn(f) => &f.mods,
            Member::Prop(p) => &p.mods,
        }
    }

    pub fn doc(&self) -> Option<&Doc> {
        match self {
            Member::Fn(f) => f.doc.as_ref(),
            Member::Prop(p) => p.doc.as_ref(),
        }
    }
}

/// A Java field, or a Kotlin property with its accessors folded in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropDecl {
    pub name: String,
    /// Written type. `None` means Kotlin inferred it: resolve from the accessor or initializer.
    pub ty: Option<Ty>,
    pub mods: Vec<String>,
    pub anns: Vec<Annotation>,
    pub doc: Option<Doc>,
    /// Java: declared field. Kotlin: `val`.
    pub readonly: bool,
    /// A `get()` accessor exists (Kotlin explicit, or a Java `getX()` method).
    pub getter: bool,
    pub setter: bool,
    /// Kotlin `get() = …` body text, when present: the last resort for an inferred type.
    pub getter_body: Option<String>,
    /// Annotations written on the accessor, not on the field: `@get:JsonIgnore`, `@JsonProperty` on `getX()`.
    pub getter_anns: Vec<Annotation>,
    pub setter_anns: Vec<Annotation>,
    /// Kotlin primary-constructor parameter or Java record component.
    pub constructor: bool,
    /// No backing field: the property exists because a `getX()`/`get()` accessor does.
    pub from_accessor: bool,
    pub initializer: Option<String>,
    pub line: u32,
}

impl PropDecl {
    pub fn new(name: &str, line: u32) -> Self {
        Self {
            name: name.to_string(),
            ty: None,
            mods: Vec::new(),
            anns: Vec::new(),
            doc: None,
            readonly: false,
            getter: false,
            setter: false,
            getter_body: None,
            getter_anns: Vec::new(),
            setter_anns: Vec::new(),
            constructor: false,
            from_accessor: false,
            initializer: None,
            line,
        }
    }

    pub fn has_ann(&self, name: &str) -> bool {
        self.anns.iter().any(|a| a.is(name))
    }

    pub fn ann(&self, name: &str) -> Option<&Annotation> {
        self.anns.iter().find(|a| a.is(name))
    }

    /// Annotation on the read side, wherever it was written: `@get:JsonIgnore` counts.
    pub fn getter_ann(&self, name: &str) -> Option<&Annotation> {
        self.getter_anns.iter().chain(self.anns.iter()).find(|a| a.is(name))
    }

    pub fn is_ignored(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.ignored())
    }

    pub fn describe(&self) -> String {
        self.doc.as_ref().map(|d| d.describe()).unwrap_or_default()
    }

    pub fn summary(&self) -> Option<&str> {
        self.doc.as_ref().map(|d| d.summary.as_str()).filter(|s| !s.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<Arg>,
    /// Java `void` and Kotlin `Unit` are recorded as `Ty::unit()`.
    pub ret: Option<Ty>,
    pub mods: Vec<String>,
    pub anns: Vec<Annotation>,
    pub doc: Option<Doc>,
    pub throws: Vec<String>,
    /// Body text, `None` for abstract/interface methods without a default.
    pub body: Option<String>,
    pub line: u32,
}

impl FnDecl {
    pub fn new(name: &str, line: u32) -> Self {
        Self {
            name: name.to_string(),
            type_params: Vec::new(),
            params: Vec::new(),
            ret: None,
            mods: Vec::new(),
            anns: Vec::new(),
            doc: None,
            throws: Vec::new(),
            body: None,
            line,
        }
    }

    pub fn has_ann(&self, name: &str) -> bool {
        self.anns.iter().any(|a| a.is(name))
    }

    pub fn ann(&self, name: &str) -> Option<&Annotation> {
        self.anns.iter().find(|a| a.is(name))
    }

    pub fn is_public(&self) -> bool {
        self.mods.iter().any(|m| m == "public") || self.mods.iter().all(|m| m != "private" && m != "protected")
    }

    pub fn is_static(&self) -> bool {
        self.mods.iter().any(|m| m == "static")
    }

    pub fn is_ignored(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.ignored())
    }

    pub fn summary(&self) -> Option<&str> {
        self.doc.as_ref().map(|d| d.summary.as_str()).filter(|s| !s.is_empty())
    }

    pub fn describe(&self) -> String {
        self.doc.as_ref().map(|d| d.describe()).unwrap_or_default()
    }

    /// `getName` → `name`, `isOk` → `ok`, `setX` → `x`.
    pub fn bean_name(&self) -> Option<(String, bool)> {
        let rest = self
            .name
            .strip_prefix("get")
            .or_else(|| self.name.strip_prefix("is"))
            .map(|r| (r, false))
            .or_else(|| self.name.strip_prefix("set").map(|r| (r, true)))?;
        let mut c = rest.0.chars();
        let first = c.next()?;
        if !first.is_uppercase() {
            return None;
        }
        Some((first.to_lowercase().collect::<String>() + c.as_str(), rest.1))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arg {
    pub name: Option<String>,
    /// Token index of the name: lets the caller slice the source around it.
    pub name_at: Option<usize>,
    pub ty: Option<Ty>,
    pub anns: Vec<Annotation>,
    /// Kotlin binding keyword: `val` / `var`. `None` in Java.
    pub binding: Option<String>,
    /// Raw default text.
    pub default: Option<String>,
    pub vararg: bool,
}

impl Arg {
    pub fn has_ann(&self, name: &str) -> bool {
        self.anns.iter().any(|a| a.is(name))
    }

    pub fn ann(&self, name: &str) -> Option<&Annotation> {
        self.anns.iter().find(|a| a.is(name))
    }
}
