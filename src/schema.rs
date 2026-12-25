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
//!
//! What the serializer decides is read from the source: `@JsonIgnore` and its use-site targets,
//! `@JsonProperty`, `@JsonFormat`, `@JsonValue`, and a class's own `@JsonIgnoreProperties`. The
//! project's rules files decide what the annotations leave open, and outrank them where they overlap.

use crate::config::{Attr, Features, Site, What};
use crate::lang::FileModel;
use crate::lang::jvm::{AnnValue, Annotation, ClassDecl, ClassKind, PropDecl};
use crate::lang::typeexpr::{Ty, TyKind, parse_type_str};
use crate::resolve::{Classes, Config, Decl, Via};
use crate::route::Param;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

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
        self.key_as(self.fqn.rsplit('.').next().unwrap_or(&self.fqn))
    }

    /// The same, with a name the rules gave the class in place of its own.
    fn key_as(&self, base: &str) -> String {
        let mut out = base.to_string();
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
    /// Which serializer families the scan was told to read, carried so a field's annotations are
    /// asked the same questions everywhere the type is expanded.
    features: Features,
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
        let features = cfg.features.clone();
        Self {
            classes,
            cfg,
            features,
            named: HashMap::new(),
            taken: HashSet::new(),
            parts: BTreeMap::new(),
            notes: Vec::new(),
        }
    }

    /// The schema for `ty` as written in `ctx`, with every model it needs already collected.
    pub fn of(&mut self, ty: &Ty, ctx: &Ctx<'_>) -> Value {
        self.shape_of(ty, ctx, 0)
    }

    /// The collected `components/schemas`, in name order.
    pub fn parts(self) -> Value {
        Value::Object(self.parts.into_iter().collect::<Map<_, _>>())
    }

    /// The models collected so far, leaving the reader empty again: a document writes them once its
    /// operations have named everything they need.
    pub fn held(&mut self) -> Value {
        Value::Object(std::mem::take(&mut self.parts).into_iter().collect::<Map<_, _>>())
    }

    /// The shape of `ty` as written inside the declaration `owner`. `None` when that declaration has
    /// no source: an endpoint whose controller was never read carries no model rather than a made-up one.
    pub fn shape_of_written(&mut self, owner: &str, ty: &Ty) -> Option<Value> {
        let decl = self.classes.at(owner)?;
        Some(self.shape_of(ty, &Ctx::at(&decl), 0))
    }

    /// The shape of one handler argument: the type written beside it, with what `@Schema` says about
    /// it and the constraints the annotations put on the parameter itself.
    pub fn parameter(&mut self, arg: &Param, owner: &str) -> Option<Value> {
        let decl = self.classes.at(owner)?;
        let ctx = Ctx::at(&decl);
        let mut told = Declared::default();
        let mut holds = Checked::default();
        let mut said = None;
        for a in &arg.anns {
            told.read(a, &self.features);
            holds.read(a, &self.features);
            // Only Jackson speaks of a format among the serializers; Spring's own says the same shape.
            if a.is("JsonFormat") && self.features.jackson || a.is("DateTimeFormat") {
                said = date_format(a).or(said);
            }
        }
        let written = told
            .arrives
            .as_deref()
            .and_then(|text| declared_type(text, told.format.as_deref(), ctx.file.kotlin))
            .or_else(|| arg.ty.clone())?;
        let schema = self.shape_of(&written, &ctx, 0);
        let mut extra: Vec<(&str, Value)> = Vec::new();
        if let Some(text) = told.description.clone().or_else(|| arg.description.clone()) {
            extra.push(("description", json!(text)));
        }
        if let Some(one) = told.title.clone() {
            extra.push(("title", json!(one)));
        }
        if told.nullable == Some(true) {
            extra.push(("nullable", json!(true)));
        }
        if let Some(one) = told.format.clone() {
            extra.push(("format", json!(one)));
        } else if let Some(one) = said.filter(|_| schema.get("type").and_then(Value::as_str) == Some("string")) {
            extra.push(("format", json!(one)));
        }
        for (key, given) in [("example", told.example.clone()), ("default", told.default.or(arg.default.clone()))] {
            if let Some(one) = given {
                extra.push((key, typed(&one, &schema)));
            }
        }
        if let Some(list) = told.one_of.clone() {
            extra.push(("enum", json!(list.iter().map(|one| typed(one, &schema)).collect::<Vec<_>>())));
        }
        for (key, value) in told.held.clone() {
            if fits(key, &schema) {
                extra.push((key, value));
            }
        }
        for (key, value) in holds.written(&schema) {
            if !extra.iter().any(|pair| pair.0 == key) {
                extra.push((key, value));
            }
        }
        Some(around(schema, extra))
    }

    /// An object argument as the fields it brings: name, shape, whether a request has to carry it.
    /// `@ParameterObject` and a bare command object are these written into the query string, not one
    /// value, so a document lists them the way a caller sends them.
    pub fn fields_of(&mut self, owner: &str, ty: &Ty) -> Option<Vec<(String, Value, bool)>> {
        let written = self.shape_of_written(owner, ty)?;
        let held = match reference(&written) {
            Some(name) => self.parts.get(&name)?.clone(),
            None => written,
        };
        let props = held.get("properties")?.as_object()?;
        let must: Vec<&str> = held
            .get("required")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        Some(props.iter().map(|(name, one)| (name.clone(), one.clone(), must.contains(&name.as_str()))).collect())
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
        let deepest = self.features.max_deep;
        if depth > deepest {
            return Err(format!("{}：类型链超过 {deepest} 层，未继续展开", ty.display()));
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
        let fqn = r.fqn;
        // A rule can say a type arrives as another one: `json.rule.convert[java.lang.Long]=java.lang.String`.
        for attr in [Attr::Convert, Attr::ClassType] {
            if let Some(to) = self.cfg.book.ask(attr, &Site::new(&ctx.file.path, &fqn, "", &[])) {
                let written =
                    parse_type_str(&to, ctx.file.kotlin).ok_or_else(|| format!("{fqn}：规则给的 {to} 读不出来"))?;
                return self.goal(&written, ctx, depth + 1);
            }
        }
        if let Some(decl) = self.classes.at(&fqn) {
            let told = Declared::on(decl.class, &self.features);
            if told.drop {
                return Err(format!("{fqn}：源码把它标为隐藏，不展开"));
            }
            if let Some(word) = told.arrives
                && let Some(written) = declared_type(&word, told.format.as_deref(), ctx.file.kotlin)
            {
                // `@Schema(type = "string")` on the class itself: a Long id the author sends as text.
                return self.goal(&written, ctx, depth + 1);
            }
        }
        if let Some(decl) = self.classes.at(&fqn)
            && let Some(one) = written_value(decl.class, &self.features)
        {
            // A type Jackson writes as one value: `@JsonValue` says which, read where it was written.
            return self.goal(one, &Ctx::at(&decl), depth + 1);
        }
        Ok(Goal { fqn, args, nullable: ty.nullable })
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

    /// Whether an interface describes a shape after all: something on it, or on what it extends, that a
    /// serializer writes out. A marker interface and a service interface have nothing to file, and an
    /// empty object would say more than the source does.
    fn declares(&self, decl: Decl<'b>) -> bool {
        decl.class.kind == ClassKind::Interface
            && self.classes.supers(&decl).iter().any(|here| !visible(here.class).is_empty())
    }

    /// The model for a project class, filed under a name, and the caller's reference to it. The name
    /// is claimed before the fields are read, so a type that holds itself ends here.
    fn model(&mut self, decl: Decl<'b>, goal: &Goal, depth: usize) -> Option<String> {
        if !matches!(decl.class.kind, ClassKind::Class | ClassKind::Record | ClassKind::Enum | ClassKind::Object)
            && !self.declares(decl)
        {
            self.note(&format!("{}：{}，不是数据", goal.fqn, kind_word(decl.class.kind)));
            return None;
        }
        let told = Declared::on(decl.class, &self.features);
        let alias = self
            .cfg
            .book
            .ask(Attr::ClassAlias, &Site::new(&decl.file.path, &goal.fqn, "", &[]))
            .or_else(|| told.name.clone());
        let named = alias.clone().filter(|name| component_safe(name));
        let name = self.claim(goal, named.clone());
        if self.parts.contains_key(&name) {
            return Some(name);
        }
        self.parts.insert(name.clone(), json!({}));
        let hidden = ignored_names(decl.class, &self.features);
        let text = told.description.or_else(|| described(&decl.class.describe()).map(str::to_string));
        let mut body = if decl.class.kind == ClassKind::Enum {
            self.enum_body(decl, &hidden, text.as_deref())
        } else {
            self.fields(decl, goal, depth, text.as_deref())
        };
        // A name the key cannot hold — Chinese, say — is still worth telling the reader.
        if named.is_none()
            && let Some(alias) = alias
        {
            body["title"] = json!(alias);
        }
        if let Some(one) = told.title {
            body["title"] = json!(one);
        }
        self.parts.insert(name.clone(), body);
        Some(name)
    }

    /// An enum as the names it allows; 3.0 has nowhere to put a constant's own comment.
    fn enum_body(&mut self, decl: Decl<'b>, hidden: &[String], text: Option<&str>) -> Value {
        let names: Vec<String> = decl
            .class
            .consts
            .iter()
            .filter(|c| {
                let site = Site::new(&decl.file.path, decl.fqn, &c.name, &c.anns);
                let code = c.doc.as_ref().is_some_and(|d| d.ignored())
                    || self.features.jackson && c.anns.iter().any(|a| a.is("JsonIgnore"))
                    || hidden.iter().any(|held| held == &c.name);
                !self.cfg.book.is_ignored(What::Field, &site, code)
            })
            .map(|c| c.name.clone())
            .collect();
        let mut out = json!({ "type": "string", "enum": names });
        if let Some(text) = text {
            out["description"] = json!(text);
        }
        out
    }

    /// The component name for one use of a type: the short one while it is free, the qualified one
    /// after another package has taken it.
    fn claim(&mut self, goal: &Goal, named: Option<String>) -> String {
        let identity = goal.identity();
        if let Some(found) = self.named.get(&identity) {
            return found.clone();
        }
        let mut name = named.map_or_else(|| goal.key(), |base| goal.key_as(&base));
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
    fn fields(&mut self, decl: Decl<'b>, goal: &Goal, depth: usize, text: Option<&str>) -> Value {
        let mut props = Map::new();
        let mut required: Vec<String> = Vec::new();
        let chain = self.classes.supers(&decl);
        // GSON writes an unmarked field unless the class was written with `@Expose` at all: the
        // annotation exists to say which fields the author means, and a serializer configured to
        // honour it drops the rest. Told once per class, since the reader cannot see the difference.
        let only_exposed = self.features.gson
            && chain.iter().any(|here| visible(here.class).iter().any(|p| p.anns.iter().any(|a| a.is("Expose"))));
        if only_exposed {
            self.note(&format!("{}：只展开带 @Expose 的字段", goal.fqn));
        }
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
            let hidden = ignored_names(here.class, &self.features);
            for p in visible(here.class) {
                let Some((name, schema, must)) = self.property(p, &ctx, *here, &hidden, only_exposed, depth) else {
                    continue;
                };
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
        if let Some(text) = text {
            out["description"] = json!(text);
        }
        out
    }

    /// One field: what its annotations and the rules say it is, whether it stays in, and whether a
    /// request has to carry it.
    fn property(
        &mut self,
        p: &PropDecl,
        ctx: &Ctx<'_>,
        decl: Decl<'b>,
        hidden: &[String],
        only_exposed: bool,
        depth: usize,
    ) -> Option<(String, Value, bool)> {
        let said = Serialization::of(p, &self.features);
        let holds = Checked::of(p, &self.features);
        let told = Declared::of(p, &self.features);
        let site = Site::new(&decl.file.path, decl.fqn, &p.name, &p.anns);
        let name = self
            .cfg
            .book
            .ask(Attr::FieldName, &site)
            .or_else(|| told.name.clone())
            .or_else(|| said.name.clone())
            .unwrap_or_else(|| p.name.clone());
        let site = Site::new(&decl.file.path, decl.fqn, &name, &p.anns);
        let code = p.is_ignored()
            || said.drop
            || told.drop
            || only_exposed && !said.exposed
            || hidden.iter().any(|held| held == &name);
        if self.cfg.book.is_ignored(What::Field, &site, code) {
            return None;
        }
        // A Kotlin property written `private` has no accessor the serializer can reach either — its
        // JSON is absent, unlike a Java field whose getters a plugin generates. A constructor takes it
        // regardless, and naming it in an annotation is how the source brings the rest back.
        if ctx.file.kotlin && !p.constructor && said.name.is_none() && p.mods.iter().any(|m| m == "private") {
            return None;
        }
        // What the field holds: the rule first, then the shape the API annotation names, then
        // `@JsonFormat(shape = STRING)`, then the source.
        let declared =
            told.arrives.as_deref().and_then(|text| declared_type(text, told.format.as_deref(), ctx.file.kotlin)).map(
                |mut one| {
                    one.nullable |= p.ty.as_ref().is_some_and(|t| t.nullable);
                    one
                },
            );
        let ty = self
            .cfg
            .book
            .ask(Attr::FieldType, &site)
            .and_then(|text| parse_type_str(&text, ctx.file.kotlin))
            .or(declared)
            .or_else(|| said.as_string.then(|| as_text(p)))
            .or_else(|| p.ty.clone());
        let Some(ty) = ty else {
            // Kotlin inferred it: `val label get() = …` has no written type to read.
            self.note(&format!("{}#{}：类型是推断出来的，未展开", decl.fqn, p.name));
            return None;
        };
        let schema = self.shape_of(&ty, ctx, depth);
        let mut extra: Vec<(&str, Value)> = Vec::new();
        let text = told.description.or(said.description).or_else(|| described(&p.describe()).map(str::to_string));
        if let Some(text) = text {
            extra.push(("description", json!(text)));
        }
        if let Some(one) = told.title {
            extra.push(("title", json!(one)));
        }
        // A field nothing can write in is read-only; one `@get:JsonIgnore` hides is write-only.
        let read_only = self.cfg.book.flag(Attr::FieldReadonly, &site).or(told.read_only).unwrap_or(said.read_only);
        let write_only = told.write_only.unwrap_or(said.write_only);
        // An `accessMode` already answered both sides, so the accessors are not read into it.
        let unwritten = told.read_only.is_none() && told.write_only.is_none();
        if !write_only && (read_only || unwritten && (p.getter || p.readonly) && !p.setter && !p.constructor) {
            extra.push(("readOnly", json!(true)));
        }
        if write_only {
            extra.push(("writeOnly", json!(true)));
        }
        if told.nullable == Some(true) {
            extra.push(("nullable", json!(true)));
        }
        if let Some(one) = told.format {
            extra.push(("format", json!(one)));
        } else if let Some(one) = said.format.filter(|_| schema.get("type").and_then(Value::as_str) == Some("string")) {
            extra.push(("format", json!(one)));
        }
        if let Some(one) = told.example {
            extra.push(("example", typed(&one, &schema)));
        }
        if let Some(one) = told.default {
            extra.push(("default", typed(&one, &schema)));
        }
        if let Some(list) = told.one_of {
            extra.push(("enum", json!(list.iter().map(|one| typed(one, &schema)).collect::<Vec<_>>())));
        }
        for (key, value) in told.held {
            if fits(key, &schema) {
                extra.push((key, value));
            }
        }
        // What validation adds is where the source left a gap: a constraint the serializer already
        // answered in its own words keeps those.
        for (key, value) in holds.written(&schema) {
            if !extra.iter().any(|pair| pair.0 == key) {
                extra.push((key, value));
            }
        }
        let must = self
            .cfg
            .book
            .flag(Attr::FieldRequired, &site)
            .or(told.required)
            .unwrap_or(said.required || holds.required || is_required(&ty, p, ctx.file.kotlin));
        Some((name, around(schema, extra), must))
    }

    /// Library types whose JSON the library fixes and no project file declares. Spring Data's pages go
    /// with Spring, which is always read; the two paging plugins answer to the paging switch.
    fn paged(&mut self, goal: &Goal, depth: usize) -> Option<Value> {
        if PAGED.contains(&goal.fqn.as_str()) && !self.features.paging {
            return None;
        }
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
            // The concrete class answers the same fields as the interface it implements: a handler
            // returning `Page<T>` says the same JSON as one returning `IPage<T>`.
            "com.baomidou.mybatisplus.core.metadata.IPage"
            | "com.baomidou.mybatisplus.extension.plugins.pagination.Page" => json!({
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
/// unless it only arrives through a constructor. A rule or `@JsonFormat` that rewrote the type
/// keeps the mark the source gave.
fn is_required(ty: &Ty, p: &PropDecl, kotlin: bool) -> bool {
    let defaulted = p.initializer.as_deref().is_some_and(|v| !v.trim().is_empty());
    !defaulted && (kotlin && !ty.nullable || !kotlin && p.constructor)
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

/// The component a schema names, whether it points at it directly or wraps it in `allOf`.
fn reference(schema: &Value) -> Option<String> {
    let word = |value: &Value| {
        value.as_str().map(|r| r.rsplit('/').next().unwrap_or("").to_string()).filter(|n| !n.is_empty())
    };
    if let Some(name) = schema.get("$ref").and_then(&word) {
        return Some(name);
    }
    schema.get("allOf")?.as_array()?.iter().find_map(word)
}

/// `nullable` beside a type, which is how OpenAPI 3.0 says a value may be absent.
fn nullable(mut schema: Value, may_be_null: bool) -> Value {
    if may_be_null && schema.get("$ref").is_none() {
        schema["nullable"] = json!(true);
    }
    schema
}

/// The names a class strikes out for its serializer: Jackson's `@JsonIgnoreProperties({"password"})`
/// and Fastjson's `@JSONType(ignores = {"password"})` say the same thing under different names.
fn ignored_names(class: &ClassDecl, f: &Features) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in &class.anns {
        if !(a.is("JsonIgnoreProperties") && f.jackson || a.is("JSONType") && f.fastjson) {
            continue;
        }
        for one in a.list_arg("value").into_iter().chain(a.list_arg("ignores")) {
            if !out.contains(&one) {
                out.push(one);
            }
        }
    }
    out
}

/// A type Jackson writes as one value: the return type of its `@JsonValue` method. Neither GSON nor
/// Fastjson says it in the source; both swap the whole serializer for that, which nothing can read.
fn written_value<'a>(class: &'a ClassDecl, f: &Features) -> Option<&'a Ty> {
    if !f.jackson {
        return None;
    }
    class.fns().find(|fun| fun.anns.iter().any(|a| a.is("JsonValue"))).and_then(|fun| fun.ret.as_ref())
}

/// Whether a name can be an OpenAPI component key: 3.0 allows letters, digits, and `.` `-` `_`.
fn component_safe(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The text a number arrives as when Jackson was told to write it that way.
fn as_text(p: &PropDecl) -> Ty {
    let mut out = Ty::name("java.lang.String");
    out.nullable = p.ty.as_ref().is_some_and(|t| t.nullable);
    out
}

/// What the serializer libraries say about one property, read where the annotation was written.
/// Jackson, GSON and Fastjson each have their own words for the same four questions — what the field
/// is called on the wire, whether it is there at all, which direction it travels, what shape a date
/// arrives as — and a project usually carries one of them. An answer from a family the settings page
/// switched off is not read, so a GSON project cannot be renamed by a stray `@JsonProperty`.
#[derive(Default)]
struct Serialization {
    name: Option<String>,
    description: Option<String>,
    /// Absent from the JSON either way: `@JsonIgnore` on the field.
    drop: bool,
    /// The request cannot carry it; only a response has it.
    read_only: bool,
    /// The response never shows it; only a request has it.
    write_only: bool,
    required: bool,
    as_string: bool,
    /// A date written to a pattern: the shape stays text, and the pattern says which of the two.
    format: Option<&'static str>,
    /// The field carries GSON's `@Expose`, which is the whole of what that annotation means.
    exposed: bool,
}

/// Which side of a property an annotation reached: reading it out, writing it in, or both.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Read,
    Write,
    Both,
}

impl Serialization {
    fn of(p: &PropDecl, f: &Features) -> Self {
        let mut out = Self::default();
        for a in &p.anns {
            let side = match a.target.as_deref() {
                Some("get") => Side::Read,
                Some("set") => Side::Write,
                _ => Side::Both,
            };
            out.read(a, side, f);
        }
        for a in &p.getter_anns {
            out.read(a, Side::Read, f);
        }
        for a in &p.setter_anns {
            out.read(a, Side::Write, f);
        }
        out
    }

    fn read(&mut self, a: &Annotation, side: Side, f: &Features) {
        match a.simple() {
            // Hiding one accessor leaves the other: the field arrives, or is sent, but not both.
            // `@JsonIgnore(false)` says the opposite of the annotation's name.
            "JsonIgnore" if f.jackson && a.bool_arg("value") != Some(false) => match side {
                Side::Read => self.write_only = true,
                Side::Write => self.read_only = true,
                Side::Both => self.drop = true,
            },
            "JsonProperty" if f.jackson => {
                self.name = a.str_arg("value").or_else(|| a.str_arg("name")).or(self.name.take());
                self.required |= a.bool_arg("required").unwrap_or(false);
                match constant(a, "access").as_deref() {
                    Some("READ_ONLY") => self.read_only = true,
                    Some("WRITE_ONLY") => self.write_only = true,
                    _ => {}
                }
            }
            "JsonSetter" if f.jackson => self.name = self.name.take().or_else(|| a.str_arg("value")),
            "JsonPropertyDescription" if f.jackson => {
                self.description = a.str_arg("value").or_else(|| self.description.take())
            }
            "JsonFormat" if f.jackson => {
                self.as_string |= constant(a, "shape").as_deref() == Some("STRING");
                self.format = date_format(a).or(self.format);
            }
            // GSON calls a field something else. `alternate` names the same value for reading, so the
            // first of them answers when the name itself was left blank.
            "SerializedName" if f.gson => {
                let written = a
                    .str_arg("value")
                    .filter(|one| !one.is_empty())
                    .or_else(|| a.list_arg("alternate").into_iter().next());
                self.name = written.or(self.name.take());
            }
            // `@Expose` is a mark first; its two arguments narrow which direction stays open. A
            // `serialize = false` says nothing goes out, which is what a write-only field is.
            "Expose" if f.gson => {
                self.exposed = true;
                if a.bool_arg("serialize") == Some(false) && side != Side::Write {
                    self.write_only = true;
                }
                if a.bool_arg("deserialize") == Some(false) && side != Side::Read {
                    self.read_only = true;
                }
            }
            // Fastjson writes the name, the direction, and a date's pattern in one annotation.
            "JSONField" if f.fastjson => {
                self.name = a.str_arg("name").or_else(|| a.str_arg("value")).or(self.name.take());
                if a.bool_arg("serialize") == Some(false) && side != Side::Write {
                    self.write_only = true;
                }
                if a.bool_arg("deserialize") == Some(false) && side != Side::Read {
                    self.read_only = true;
                }
                self.format = a.str_arg("format").as_deref().and_then(pattern_format).or(self.format);
            }
            // Spring's own binding format. A body field never runs through it, but DTOs shared with
            // query binding carry it, and it says the same shape in the same letters.
            "DateTimeFormat" => self.format = date_format(a).or(self.format),
            _ => {}
        }
    }
}

/// What the API annotations say a member is: `@Schema`, and `@ApiModel*` in the 2.x spelling, each
/// family read only while its own switch is on. These are the author's words about the wire format, so
/// they outrank what a serializer's inference suggests; the project's rules files still outrank them,
/// and the schema keys they name are written as given.
#[derive(Default)]
struct Declared {
    name: Option<String>,
    description: Option<String>,
    title: Option<String>,
    /// `hidden = true`, or `@ApiIgnore`: the member is not part of the API.
    drop: bool,
    required: Option<bool>,
    nullable: Option<bool>,
    read_only: Option<bool>,
    write_only: Option<bool>,
    /// `type`/`dataType`: the shape named in the annotation, in whatever spelling the source used.
    arrives: Option<String>,
    format: Option<String>,
    /// `allowableValues`, as written: the schema's type decides how to read each one.
    one_of: Option<Vec<String>>,
    example: Option<String>,
    /// `defaultValue`: what the server uses when the request leaves the field out.
    default: Option<String>,
    held: Vec<(&'static str, Value)>,
}

impl Declared {
    fn of(p: &PropDecl, f: &Features) -> Self {
        let mut out = Self::default();
        for a in p.anns.iter().chain(&p.getter_anns).chain(&p.setter_anns) {
            out.read(a, f);
        }
        out
    }

    fn on(class: &ClassDecl, f: &Features) -> Self {
        let mut out = Self::default();
        for a in &class.anns {
            out.read(a, f);
        }
        out
    }

    fn read(&mut self, a: &Annotation, f: &Features) {
        match a.simple() {
            "Schema" if f.swagger3 => self.openapi(a),
            "ApiModelProperty" if f.swagger2 => self.legacy(a),
            "ApiModel" if f.swagger2 => {
                self.description = a.str_arg("description").or_else(|| a.str_arg("value")).or(self.description.take());
                self.name = a.str_arg("value").or_else(|| self.name.take());
                self.drop |= a.bool_arg("hidden") == Some(true);
            }
            "ApiIgnore" if f.swagger2 => self.drop = true,
            _ => {}
        }
    }

    /// Swagger 2.0 spelled these answers out as `value`, `dataType` and a comma list of allowed ones.
    fn legacy(&mut self, a: &Annotation) {
        self.description = a.str_arg("value").or_else(|| a.str_arg("notes")).or(self.description.take());
        self.name = a.str_arg("name").or_else(|| self.name.take());
        self.drop |= a.bool_arg("hidden") == Some(true);
        self.required = a.bool_arg("required").or(self.required);
        self.read_only = a.bool_arg("readOnly").or(self.read_only);
        self.arrives = a.str_arg("dataType").or_else(|| self.arrives.take());
        self.format = a.str_arg("format").or_else(|| self.format.take());
        self.example = a.str_arg("example").or_else(|| self.example.take());
        self.one_of = a
            .str_arg("allowableValues")
            .map(|text| text.split(',').map(str::trim).map(str::to_string).collect())
            .or_else(|| self.one_of.take());
    }

    /// `@Schema` carries the OpenAPI keys themselves, plus the two answers that have no schema word.
    fn openapi(&mut self, a: &Annotation) {
        self.name = a.str_arg("name").or_else(|| self.name.take());
        self.description = a.str_arg("description").or_else(|| self.description.take());
        self.title = a.str_arg("title").or_else(|| self.title.take());
        self.drop |= a.bool_arg("hidden") == Some(true);
        self.nullable = a.bool_arg("nullable").or(self.nullable);
        self.required = a.bool_arg("required").or(self.required);
        self.read_only = a.bool_arg("readOnly").or(self.read_only);
        self.write_only = a.bool_arg("writeOnly").or(self.write_only);
        self.arrives = a
            .str_arg("type")
            .or_else(|| a.arg("implementation").and_then(class_literal))
            .or_else(|| self.arrives.take());
        self.format = a.str_arg("format").or_else(|| self.format.take());
        self.example = a.str_arg("example").or_else(|| self.example.take());
        self.default = a.str_arg("defaultValue").or_else(|| self.default.take());
        let listed = a.list_arg("allowableValues");
        if !listed.is_empty() {
            self.one_of = Some(listed);
        }
        match constant(a, "requiredMode").as_deref() {
            Some("REQUIRED") => self.required = Some(true),
            Some("NOT_REQUIRED") => self.required = Some(false),
            _ => {}
        }
        match constant(a, "accessMode").as_deref() {
            Some("READ_ONLY") => {
                self.read_only = Some(true);
                self.write_only = Some(false);
            }
            Some("WRITE_ONLY") => {
                self.read_only = Some(false);
                self.write_only = Some(true);
            }
            Some("READ_WRITE") => {
                self.read_only = Some(false);
                self.write_only = Some(false);
            }
            _ => {}
        }
        for key in ["minLength", "maxLength", "minItems", "maxItems", "multipleOf"] {
            if let Some(one) = number(a, key) {
                self.held.push((key, number_of(one)));
            }
        }
        if let Some(one) = a.str_arg("pattern") {
            self.held.push(("pattern", json!(one)));
        }
        // 3.0 keeps a bound exclusive by saying so beside it, the way validation does.
        if let Some(one) = number(a, "minimum") {
            self.held.push(("minimum", number_of(one)));
            if a.bool_arg("exclusiveMinimum") == Some(true) {
                self.held.push(("exclusiveMinimum", json!(true)));
            }
        }
        if let Some(one) = number(a, "maximum") {
            self.held.push(("maximum", number_of(one)));
            if a.bool_arg("exclusiveMaximum") == Some(true) {
                self.held.push(("exclusiveMaximum", json!(true)));
            }
        }
    }
}

/// `implementation = Status.class`: the class the author points at, named as written.
fn class_literal(value: &AnnValue) -> Option<String> {
    match value {
        AnnValue::Name(one) | AnnValue::Expr(one) => Some(one.trim_end_matches(".class").to_string()),
        _ => None,
    }
}

/// The type an annotation names for a field: a JSON word (`type = "integer"`), or the class the
/// source wrote (`dataType = "Date"`). An array or object says nothing the source did not.
fn declared_type(text: &str, format: Option<&str>, kotlin: bool) -> Option<Ty> {
    let word = text.trim();
    let java = match word.to_ascii_lowercase().as_str() {
        "string" | "str" => "java.lang.String",
        "integer" | "int" => match format {
            Some("int64") => "java.lang.Long",
            _ => "java.lang.Integer",
        },
        "long" | "int64" => "java.lang.Long",
        "number" | "double" => "java.lang.Double",
        "float" => "java.lang.Float",
        "boolean" | "bool" => "java.lang.Boolean",
        "date" | "date-time" | "bigdecimal" | "biginteger" => return parse_type_str(word, kotlin),
        _ => return parse_type_str(word, kotlin),
    };
    Some(Ty::name(java))
}

/// A value an annotation wrote as text, in the shape the schema says: `defaultValue = "10"` on an
/// integer is the number 10, and `"true"` on a boolean is the flag.
pub(crate) fn typed(text: &str, schema: &Value) -> Value {
    let one = text.trim();
    match schema.get("type").and_then(Value::as_str) {
        Some("integer") | Some("number") => match one.parse::<f64>() {
            Ok(v) => number_of(v),
            Err(_) => json!(text),
        },
        Some("boolean") => match one {
            "true" => json!(true),
            "false" => json!(false),
            _ => json!(text),
        },
        _ => json!(text),
    }
}

/// Whether a bound says something about the shape the value finally has: a length belongs to text, a
/// range to a number. A rule that moved the field elsewhere leaves the bounds behind.
fn fits(key: &str, schema: &Value) -> bool {
    let shape = schema.get("type").and_then(Value::as_str).unwrap_or("");
    match key {
        "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" | "multipleOf" => {
            shape == "integer" || shape == "number"
        }
        "minLength" | "maxLength" | "pattern" => shape == "string",
        "minItems" | "maxItems" => shape == "array",
        _ => true,
    }
}

/// An annotation value written as a constant: `Access.READ_ONLY` and `READ_ONLY` both say the same.
fn constant(a: &Annotation, name: &str) -> Option<String> {
    match a.arg(name)? {
        AnnValue::Name(one) | AnnValue::Expr(one) => Some(one.rsplit('.').next().unwrap_or(one).to_uppercase()),
        other => Some(other.raw().to_uppercase()),
    }
}

/// What Bean Validation says about a value, read only while the switch is on. Which keys that becomes
/// depends on the shape it arrives as: a length is a string's, a count a collection's, a range a
/// number's.
#[derive(Default)]
struct Checked {
    required: bool,
    small: Option<f64>,
    large: Option<f64>,
    /// A bound and whether the value itself satisfies it.
    low: Option<(f64, bool)>,
    high: Option<(f64, bool)>,
    pattern: Option<String>,
    email: bool,
}

impl Checked {
    fn of(p: &PropDecl, f: &Features) -> Self {
        let mut out = Self::default();
        for a in p.anns.iter().chain(&p.getter_anns).chain(&p.setter_anns) {
            out.read(a, f);
        }
        out
    }

    fn read(&mut self, a: &Annotation, f: &Features) {
        if !f.validation {
            return;
        }
        // `javax.validation` and `jakarta.validation` spell the same constraints.
        match a.simple() {
            "NotNull" | "NotBlank" | "NotEmpty" => self.required = true,
            "Size" | "Length" => {
                self.small = number(a, "min").or(self.small);
                self.large = number(a, "max").or(self.large);
            }
            "Min" | "DecimalMin" => self.low = number(a, "value").map(|v| (v, a.bool_arg("inclusive") != Some(false))),
            "Max" | "DecimalMax" => {
                self.high = number(a, "value").map(|v| (v, a.bool_arg("inclusive") != Some(false)));
            }
            "Positive" => self.low = Some((0.0, false)),
            "PositiveOrZero" => self.low = Some((0.0, true)),
            "Negative" => self.high = Some((0.0, false)),
            "NegativeOrZero" => self.high = Some((0.0, true)),
            // A `regexp` written as another class's constant is a name, not a pattern.
            "Pattern" => self.pattern = a.str_arg("regexp").or_else(|| self.pattern.take()),
            "Email" => self.email = true,
            _ => {}
        }
    }

    /// The keys for the shape at hand. 3.0 keeps draft-04's `exclusiveMinimum` as a flag beside the
    /// number rather than as the number itself.
    fn written(&self, schema: &Value) -> Vec<(&'static str, Value)> {
        let mut out = Vec::new();
        let count = |one: &Option<f64>| one.map(number_of);
        match schema.get("type").and_then(Value::as_str) {
            Some("string") => {
                if let Some(one) = count(&self.small) {
                    out.push(("minLength", one));
                }
                if let Some(one) = count(&self.large) {
                    out.push(("maxLength", one));
                }
                if let Some(re) = self.pattern.as_deref() {
                    out.push(("pattern", json!(re)));
                }
                if self.email && schema.get("format").is_none() {
                    out.push(("format", json!("email")));
                }
            }
            Some("array") => {
                if let Some(one) = count(&self.small) {
                    out.push(("minItems", one));
                }
                if let Some(one) = count(&self.large) {
                    out.push(("maxItems", one));
                }
            }
            Some("integer") | Some("number") => {
                if let Some((v, both)) = self.low {
                    out.push(("minimum", number_of(v)));
                    if !both {
                        out.push(("exclusiveMinimum", json!(true)));
                    }
                }
                if let Some((v, both)) = self.high {
                    out.push(("maximum", number_of(v)));
                    if !both {
                        out.push(("exclusiveMaximum", json!(true)));
                    }
                }
            }
            _ => {}
        }
        out
    }
}

/// A bound as JSON: whole numbers keep no decimal point.
fn number_of(v: f64) -> Value {
    if v.fract() == 0.0 { json!(v as i64) } else { json!(v) }
}

/// A number an annotation wrote, however it spelled the literal.
fn number(a: &Annotation, name: &str) -> Option<f64> {
    let raw = match a.arg(name)? {
        AnnValue::Num(one) | AnnValue::Str(one) | AnnValue::Name(one) => one.clone(),
        other => other.raw(),
    };
    let text = raw.trim().trim_end_matches(['f', 'F', 'd', 'D', 'l', 'L']);
    text.parse::<f64>().ok()
}

/// The date shape a written pattern describes: with a time in it, date-time; a day alone, date.
fn pattern_format(pattern: &str) -> Option<&'static str> {
    let letters = pattern.chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>();
    if letters.is_empty() {
        return None;
    }
    Some(if letters.contains('H') || letters.contains('h') || letters.contains('m') || letters.contains('s') {
        "date-time"
    } else {
        "date"
    })
}

/// What a format annotation says a date is written as: the `pattern` letters, or the `iso` keyword.
/// `@DateTimeFormat` takes a lone pattern as its value argument; one answer per annotation, and the
/// field keeps a single format however many ways the source wrote it.
fn date_format(a: &Annotation) -> Option<&'static str> {
    a.str_arg("pattern")
        .or_else(|| a.str_arg("value"))
        .as_deref()
        .and_then(pattern_format)
        .or_else(|| constant(a, "iso").as_deref().and_then(iso_format))
}

/// The shapes `@DateTimeFormat(iso = …)` names: the ones a source actually writes, not the whole enum.
fn iso_format(iso: &str) -> Option<&'static str> {
    match iso {
        "DATE" => Some("date"),
        "TIME" => Some("time"),
        "DATE_TIME" | "DATE_TIME_OFFSET" | "BASIC_DATE_TIME" => Some("date-time"),
        _ => None,
    }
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
    // WebFlux answers a stream of the item, not the item: a Flux is what a List is to an MVC handler.
    "reactor.core.publisher.Flux",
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
    ("reactor.core.publisher.Mono", "java.lang.Object"),
];

/// The paging plugins' own shapes: a page the library writes and no project file declares. Spring
/// Data's `Page` is not here — it is Spring, which the scanner always reads.
const PAGED: &[&str] = &[
    "com.baomidou.mybatisplus.core.metadata.IPage",
    "com.baomidou.mybatisplus.extension.plugins.pagination.Page",
    "com.github.pagehelper.PageInfo",
];
