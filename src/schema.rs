//! The shape of a value: what a type named in a handler or a field means as JSON Schema, and the
//! components a document carries them in.
//!
//! A named class becomes a `$ref` and one entry under `components/schemas`, which is what makes
//! `List<User>` and `Page<User>` describe the same user once. Its fields come from the declaration
//! and everything it inherits, with the type arguments the call site wrote put back in place of the
//! parameters the class declares — so `R<LoginVo>` describes a `LoginVo` rather than an empty object.
//!
//! Only what the source says is written down. A type the project does not declare is either a
//! scalar, one of the containers, a paged result whose JSON the library itself fixes, or it stays an
//! object with a note saying whose source was missing.

use crate::config::{Attr, Site, What};
use crate::lang::FileModel;
use crate::lang::jvm::{ClassDecl, ClassKind, PropDecl};
use crate::lang::typeexpr::{Ty, TyKind};
use crate::resolve::{Classes, Config, Decl, Via};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How deep type arguments nest before a shape is a guess rather than a reading.
const DEEPEST: usize = 10;

/// A type whose names have been answered, so the file it was written in no longer matters.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Goal {
    fqn: String,
    args: Vec<Goal>,
    /// Kotlin's `?`: a value may be absent, which is what makes a field optional.
    nullable: bool,
}

impl Goal {
    /// The short name this one would like: its own, then every argument's, so `R<User>` and
    /// `R<Order>` become two models rather than one lying about both.
    fn key(&self) -> String {
        let mut out = self.fqn.rsplit('.').next().unwrap_or(&self.fqn).to_string();
        out.push_str(&self.args.iter().map(Goal::key).collect::<Vec<_>>().join(""));
        out
    }

    /// The same, spelled with the package: what two models of the same short name are told apart by.
    fn qualified(&self) -> String {
        let mut out = self.fqn.clone();
        out.push_str(&self.args.iter().map(Goal::key).collect::<Vec<_>>().join(""));
        out
    }

    /// What makes one use of a type the same model as another: identity, not name.
    fn identity(&self) -> String {
        let mut out = self.fqn.clone();
        out.push_str(&self.args.iter().map(Goal::identity).collect::<Vec<_>>().join(""));
        out
    }
}

/// Where a type was written. The file gives its imports, `enclosing` its nested classes and type
/// parameters, and `subs` what those parameters are bound to at this use.
pub struct Ctx<'a> {
    file: &'a FileModel,
    enclosing: String,
    subs: Vec<(String, Goal)>,
}

impl<'a> Ctx<'a> {
    /// The context of a declaration, with nothing bound.
    pub fn at(decl: &Decl<'a>) -> Self {
        Self { file: decl.file, enclosing: decl.fqn.to_string(), subs: Vec::new() }
    }
}

/// The models one document needs, collected as its operations are written.
pub struct Registry<'a, 'b> {
    classes: &'a Classes<'b>,
    cfg: &'a mut Config,
    /// Identity → the component name it was filed under.
    named: HashMap<String, String>,
    /// The names taken so far, which decides whether the short one is still free.
    taken: HashSet<String>,
    parts: BTreeMap<String, Value>,
    /// What the reader should hear beside the upload: a type that stayed a name, a chain too deep.
    pub notes: Vec<String>,
}

impl<'a, 'b> Registry<'a, 'b> {
    pub fn new(classes: &'a Classes<'b>, cfg: &'a mut Config) -> Self {
        Self { classes, cfg, named: HashMap::new(), taken: HashSet::new(), parts: BTreeMap::new(), notes: Vec::new() }
    }

    /// The schema for `ty` as written in `ctx`, with every model it needs already collected.
    pub fn of(&mut self, ty: &Ty, ctx: &Ctx<'_>) -> Value {
        self.shape_of(ty, ctx, 0)
    }

    /// The collected `components/schemas`, in name order.
    pub fn parts(self) -> Value {
        Value::Object(self.parts.into_iter().collect::<Map<_, _>>())
    }

    fn shape_of(&mut self, ty: &Ty, ctx: &Ctx<'_>, depth: usize) -> Value {
        match self.goal(ty, ctx, depth) {
            Ok(goal) => self.shape(&goal, depth),
            // An unreadable type still needs a place in the document; naming why beats a bare `{}`.
            Err(line) => {
                self.note(&line);
                any(&line)
            }
        }
    }

    /// Turns a written type into an answered one, recursing through its arguments. The error is the
    /// sentence a field description can carry: which type, and what stopped the reader.
    fn goal(&mut self, ty: &Ty, ctx: &Ctx<'_>, depth: usize) -> Result<Goal, String> {
        if depth > DEEPEST {
            return Err(format!("{}：类型链超过 {DEEPEST} 层，未继续展开", ty.display()));
        }
        let mut args: Vec<Goal> = Vec::new();
        for arg in ty.args() {
            match self.goal(arg, ctx, depth + 1) {
                Ok(goal) => args.push(goal),
                // A star or an unreadable argument says nothing about what the container holds.
                Err(_) if matches!(arg.kind, TyKind::Wildcard { .. }) => {}
                Err(why) => return Err(why),
            }
        }
        let written = match &ty.kind {
            TyKind::Name { name, .. } => name.clone(),
            // `String[]` and `List<String>` are the same JSON array; say it once.
            TyKind::Array { el } => {
                let mut el = self.goal(el, ctx, depth + 1)?;
                el.nullable |= ty.nullable;
                return Ok(Goal { fqn: LIST.into(), args: vec![el], nullable: false });
            }
            TyKind::Wildcard { bound: Some(b), .. } => {
                let mut bound = self.goal(b, ctx, depth + 1)?;
                bound.nullable |= ty.nullable;
                return Ok(bound);
            }
            TyKind::Wildcard { bound: None, .. } => return Err(format!("{}：没有说明它装什么", ty.display())),
            TyKind::Function { .. } => return Err(format!("{}：函数类型不是 JSON", ty.display())),
        };
        let r = self.classes.resolve(ctx.file, &ctx.enclosing, &written);
        if r.via == Via::TypeParam {
            // `T` means whatever the call site bound it to; unbound, it says nothing.
            let bound = ctx
                .subs
                .iter()
                .find(|(name, _)| *name == r.fqn)
                .map(|(_, goal)| goal.clone())
                .ok_or_else(|| format!("{written}：类型参数在这一层没有绑定"))?;
            return Ok(Goal { nullable: bound.nullable || ty.nullable, ..bound });
        }
        if r.via == Via::Unresolved {
            return Err(format!("{written}：项目里没有这个类型"));
        }
        Ok(Goal { fqn: r.fqn, args, nullable: ty.nullable })
    }

    /// The schema for an answered type: a scalar, a container of one, or a reference to a model.
    fn shape(&mut self, goal: &Goal, depth: usize) -> Value {
        if let Some(one) = scalar(&goal.fqn) {
            return nullable(one, goal.nullable);
        }
        if COLLECTIONS.contains(&goal.fqn.as_str()) {
            let items = self.arg(goal, 0, depth);
            return nullable(json!({ "type": "array", "items": items }), goal.nullable);
        }
        if MAPS.contains(&goal.fqn.as_str()) {
            let holds = self.arg(goal, 1, depth);
            return nullable(json!({ "type": "object", "additionalProperties": holds }), goal.nullable);
        }
        if let Some(inner) = CARRIED.iter().find(|(f, _)| *f == goal.fqn.as_str()) {
            // Optional, a future, a result: what arrives is what sat inside.
            let held = match goal.args.first() {
                Some(arg) => arg.clone(),
                None => Goal { fqn: inner.1.to_string(), args: Vec::new(), nullable: true },
            };
            return self.shape(&held, depth);
        }
        if let Some(decl) = self.classes.at(&goal.fqn) {
            return match self.model(decl, goal, depth) {
                Some(name) => json!({ "$ref": format!("#/components/schemas/{name}") }),
                None => any(&format!("{}：{}，没有字段可读", goal.fqn, kind_word(decl.class.kind))),
            };
        }
        match self.paged(goal, depth) {
            Some(one) => nullable(one, goal.nullable),
            None => nullable(any(&format!("{}：项目里没有它的源码", goal.fqn)), goal.nullable),
        }
    }

    /// The type at `at`, or `any` when the source named the container without saying what it holds.
    fn arg(&mut self, goal: &Goal, at: usize, depth: usize) -> Value {
        match goal.args.get(at) {
            Some(arg) => self.shape(arg, depth + 1),
            None => any("没写明装的是什么"),
        }
    }

    /// The model for a project class, filed under a name, and the caller's reference to it. The name
    /// is claimed before the fields are read, so a type that holds itself ends here.
    fn model(&mut self, decl: Decl<'b>, goal: &Goal, depth: usize) -> Option<String> {
        if !matches!(decl.class.kind, ClassKind::Class | ClassKind::Record | ClassKind::Enum | ClassKind::Object) {
            self.note(&format!("{}：{}，不是数据", goal.fqn, kind_word(decl.class.kind)));
            return None;
        }
        let name = self.claim(goal);
        if self.parts.contains_key(&name) {
            return Some(name);
        }
        self.parts.insert(name.clone(), json!({}));
        let body =
            if decl.class.kind == ClassKind::Enum { enum_body(decl.class) } else { self.fields(decl, goal, depth) };
        self.parts.insert(name.clone(), body);
        Some(name)
    }

    /// The component name for one use of a type: the short one while it is free, the qualified one
    /// after another package has taken it.
    fn claim(&mut self, goal: &Goal) -> String {
        let identity = goal.identity();
        if let Some(found) = self.named.get(&identity) {
            return found.clone();
        }
        let mut name = goal.key();
        if self.taken.contains(&name) {
            name = goal.qualified();
        }
        // Two argument lists can shorten to the same qualified name; a number keeps both readable.
        let mut n = 1;
        while self.taken.contains(&name) {
            n += 1;
            name = format!("{}{n}", goal.qualified());
        }
        self.taken.insert(name.clone());
        self.named.insert(identity, name.clone());
        name
    }

    /// A class and everything it inherits as one object, the deepest type's fields first — the order
    /// a reader meets them in the JSON.
    fn fields(&mut self, decl: Decl<'b>, goal: &Goal, depth: usize) -> Value {
        let mut props = Map::new();
        let mut required: Vec<String> = Vec::new();
        let chain = self.classes.supers(&decl);
        for here in chain.iter().rev() {
            let mut subs: Vec<(String, Goal)> = Vec::new();
            if here.fqn == decl.fqn {
                for (at, param) in decl.class.type_params.iter().enumerate() {
                    if let Some(arg) = goal.args.get(at) {
                        subs.push((param.clone(), arg.clone()));
                    }
                }
            }
            let ctx = Ctx { file: here.file, enclosing: here.fqn.to_string(), subs };
            for p in visible(here.class) {
                let Some((name, schema, must)) = self.property(p, &ctx, *here, depth) else { continue };
                // A field redeclared by a subclass keeps one entry, and the subclass decides whether
                // a request has to carry it.
                props.insert(name.clone(), schema);
                required.retain(|held| held != &name);
                if must {
                    required.push(name.clone());
                }
            }
        }
        let mut out = json!({ "type": "object", "properties": props });
        if !required.is_empty() {
            out["required"] = json!(required);
        }
        if let Some(text) = described(&decl.class.describe()) {
            out["description"] = json!(text);
        }
        out
    }

    /// One field: whether the rules leave it in, what it holds, and whether a request must carry it.
    fn property(&mut self, p: &PropDecl, ctx: &Ctx<'_>, decl: Decl<'b>, depth: usize) -> Option<(String, Value, bool)> {
        let site = Site::new(&decl.file.path, decl.fqn, &p.name, &p.anns);
        let name = self.cfg.book.ask(Attr::FieldName, &site).unwrap_or_else(|| p.name.clone());
        let site = Site::new(&decl.file.path, decl.fqn, &name, &p.anns);
        if self.cfg.book.is_ignored(What::Field, &site, p.is_ignored()) {
            return None;
        }
        let Some(ty) = p.ty.clone() else {
            // Kotlin inferred it: `val label get() = …` has no written type to read.
            self.note(&format!("{}#{}：类型是推断出来的，未展开", decl.fqn, p.name));
            return None;
        };
        let mut extra: Vec<(&str, Value)> = Vec::new();
        if let Some(text) = described(&p.describe()) {
            extra.push(("description", json!(text)));
        }
        // Read-only is what a request cannot carry: something reads the value out, and nothing in the
        // class writes it back — no setter, and not a field the constructor takes. A Kotlin `val` in a
        // primary constructor is written by that constructor, so it stays writable.
        if (p.getter || p.readonly) && !p.setter && !p.constructor {
            extra.push(("readOnly", json!(true)));
        }
        let schema = self.shape_of(&ty, ctx, depth);
        Some((name, around(schema, extra), is_required(p, ctx.file.kotlin)))
    }

    /// Library types whose JSON the library fixes and no project file declares.
    fn paged(&mut self, goal: &Goal, depth: usize) -> Option<Value> {
        let mut holds = |at: usize| self.arg(goal, at, depth);
        Some(match goal.fqn.as_str() {
            "org.springframework.data.domain.Page" | "org.springframework.data.domain.PageImpl" => json!({
                "type": "object",
                "description": "Spring Data 的分页结果",
                "properties": {
                    "content": { "type": "array", "items": holds(0) },
                    "totalElements": { "type": "integer", "format": "int64" },
                    "totalPages": { "type": "integer", "format": "int32" },
                    "size": { "type": "integer", "format": "int32" },
                    "number": { "type": "integer", "format": "int32" }
                }
            }),
            "org.springframework.data.domain.Slice" | "org.springframework.data.domain.SliceImpl" => json!({
                "type": "object",
                "description": "Spring Data 的一页结果",
                "properties": {
                    "content": { "type": "array", "items": holds(0) },
                    "size": { "type": "integer", "format": "int32" },
                    "number": { "type": "integer", "format": "int32" }
                }
            }),
            "com.baomidou.mybatisplus.core.metadata.IPage" => json!({
                "type": "object",
                "description": "MyBatis-Plus 的分页结果",
                "properties": {
                    "records": { "type": "array", "items": holds(0) },
                    "total": { "type": "integer", "format": "int64" },
                    "size": { "type": "integer", "format": "int64" },
                    "current": { "type": "integer", "format": "int64" },
                    "pages": { "type": "integer", "format": "int64" }
                }
            }),
            "com.github.pagehelper.PageInfo" => json!({
                "type": "object",
                "description": "PageHelper 的分页结果",
                "properties": {
                    "list": { "type": "array", "items": holds(0) },
                    "total": { "type": "integer", "format": "int64" },
                    "pages": { "type": "integer", "format": "int32" },
                    "pageNum": { "type": "integer", "format": "int32" },
                    "pageSize": { "type": "integer", "format": "int32" }
                }
            }),
            _ => return None,
        })
    }

    fn note(&mut self, line: &str) {
        if !self.notes.iter().any(|said| said == line) {
            self.notes.push(line.to_string());
        }
    }
}

/// Whether a request has to carry the field. Kotlin says it in the type; a Java field does not,
/// unless it only arrives through a constructor.
fn is_required(p: &PropDecl, kotlin: bool) -> bool {
    let defaulted = p.initializer.as_deref().is_some_and(|v| !v.trim().is_empty());
    !defaulted && (kotlin && !p.ty.as_ref().is_some_and(|t| t.nullable) || !kotlin && p.constructor)
}

/// Instance fields, and not the ones a serializer is told to skip.
fn visible(class: &ClassDecl) -> Vec<&PropDecl> {
    class
        .props()
        .filter(|p| !p.mods.iter().any(|m| m == "static" || m == "transient"))
        .filter(|p| !p.name.starts_with('$'))
        .collect()
}

/// A schema with keys of its own beside a reference: OpenAPI 3.0 ignores a `$ref`'s neighbours, so
/// the reference goes inside `allOf` and the rest stays outside it.
fn around(schema: Value, extra: Vec<(&str, Value)>) -> Value {
    if extra.is_empty() {
        return schema;
    }
    let mut out = match schema.get("$ref") {
        Some(_) => json!({ "allOf": [schema] }),
        None => schema,
    };
    for (key, value) in extra {
        out[key] = value;
    }
    out
}

/// `nullable` beside a type, which is how OpenAPI 3.0 says a value may be absent.
fn nullable(mut schema: Value, may_be_null: bool) -> Value {
    if may_be_null && schema.get("$ref").is_none() {
        schema["nullable"] = json!(true);
    }
    schema
}

/// An enum as the names it allows; 3.0 has nowhere to put a constant's own comment.
fn enum_body(class: &ClassDecl) -> Value {
    let names: Vec<&str> = class.consts.iter().map(|c| c.name.as_str()).collect();
    let mut out = json!({ "type": "string", "enum": names });
    if let Some(text) = described(&class.describe()) {
        out["description"] = json!(text);
    }
    out
}

/// The text of a doc comment, when it said anything.
fn described(text: &str) -> Option<&str> {
    (!text.trim().is_empty()).then_some(text.trim())
}

/// Anything goes: the honest answer for a value whose type the source never gave.
fn any(why: &str) -> Value {
    json!({ "description": why })
}

fn kind_word(kind: ClassKind) -> &'static str {
    match kind {
        ClassKind::Interface => "接口",
        ClassKind::Annotation => "注解",
        _ => "类型",
    }
}

const LIST: &str = "java.util.List";

/// What a library type arrives as. Dates are written as text, uploads as bytes, and the numbers keep
/// the precision their name says.
fn scalar(fqn: &str) -> Option<Value> {
    Some(match fqn {
        "boolean" | "java.lang.Boolean" | "kotlin.Boolean" => json!({ "type": "boolean" }),
        "char" | "java.lang.Character" | "kotlin.Char" => json!({ "type": "string", "maxLength": 1 }),
        "byte" | "short" | "int" | "java.lang.Byte" | "java.lang.Short" | "java.lang.Integer" | "kotlin.Byte"
        | "kotlin.Short" | "kotlin.Int" => json!({ "type": "integer", "format": "int32" }),
        "long" | "java.lang.Long" | "kotlin.Long" => json!({ "type": "integer", "format": "int64" }),
        "float" | "java.lang.Float" | "kotlin.Float" => json!({ "type": "number", "format": "float" }),
        "double" | "java.lang.Double" | "kotlin.Double" => json!({ "type": "number", "format": "double" }),
        "java.math.BigInteger" => json!({ "type": "integer" }),
        "java.math.BigDecimal" => json!({ "type": "number" }),
        "java.lang.String" | "java.lang.CharSequence" | "kotlin.String" => json!({ "type": "string" }),
        "java.util.UUID" => json!({ "type": "string", "format": "uuid" }),
        "java.net.URI" | "java.net.URL" => json!({ "type": "string", "format": "uri" }),
        "java.time.LocalDate" | "java.sql.Date" => json!({ "type": "string", "format": "date" }),
        "java.time.LocalDateTime"
        | "java.time.OffsetDateTime"
        | "java.time.ZonedDateTime"
        | "java.time.Instant"
        | "java.util.Date"
        | "java.sql.Timestamp" => json!({ "type": "string", "format": "date-time" }),
        "java.time.Duration" | "java.time.Period" => json!({ "type": "string" }),
        "org.springframework.web.multipart.MultipartFile" => json!({ "type": "string", "format": "binary" }),
        "void" | "java.lang.Void" | "kotlin.Unit" | "kotlin.Nothing" => json!({ "nullable": true }),
        "java.lang.Object"
        | "java.io.Serializable"
        | "java.lang.Comparable"
        | "java.lang.Number"
        | "java.lang.Enum"
        | "kotlin.Any" => json!({}),
        _ => return None,
    })
}

/// Types that arrive as a JSON array.
const COLLECTIONS: &[&str] = &[
    LIST,
    "java.util.ArrayList",
    "java.util.LinkedList",
    "java.util.Vector",
    "java.util.Stack",
    "java.util.Deque",
    "java.util.Queue",
    "java.util.ArrayDeque",
    "java.util.PriorityQueue",
    "java.util.concurrent.CopyOnWriteArrayList",
    "java.util.Set",
    "java.util.HashSet",
    "java.util.LinkedHashSet",
    "java.util.SortedSet",
    "java.util.NavigableSet",
    "java.util.TreeSet",
    "java.util.Collection",
    "java.lang.Iterable",
    "java.util.stream.Stream",
    "kotlin.collections.List",
    "kotlin.collections.Set",
    "kotlin.collections.Collection",
    "kotlin.collections.Iterable",
    "kotlin.collections.MutableList",
    "kotlin.collections.MutableSet",
];

/// Types that arrive as a JSON object keyed by what they hold.
const MAPS: &[&str] = &[
    "java.util.Map",
    "java.util.SortedMap",
    "java.util.NavigableMap",
    "java.util.HashMap",
    "java.util.LinkedHashMap",
    "java.util.TreeMap",
    "java.util.Properties",
    "java.util.concurrent.ConcurrentHashMap",
    "kotlin.collections.Map",
    "kotlin.collections.MutableMap",
];

/// Types that are not a shape of their own: what arrives is what sat inside. The second name is what
/// an unparameterised use holds, which is anything.
const CARRIED: &[(&str, &str)] = &[
    ("java.util.Optional", "java.lang.Object"),
    ("java.util.concurrent.Future", "java.lang.Object"),
    ("java.util.concurrent.CompletableFuture", "java.lang.Object"),
    ("kotlin.Result", "java.lang.Object"),
];
