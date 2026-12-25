//! Routes: the endpoints a project's sources declare, read as the server would serve them.
//!
//! A framework module turns annotations into paths; the parts every framework shares — how a class
//! prefix and a method path join, how a path is normalised, how a handler's signature and its API
//! annotations are read — live here so Spring, JAX-RS and Feign cannot drift apart in what
//! `/user/{id}` means, or in what `@Operation(summary)` is worth.

pub mod jaxrs;
pub mod spring;

use crate::config::{Features, Site, What};
use crate::lang::FileModel;
use crate::lang::common::annotations;
use crate::lang::doc::Doc;
use crate::lang::jvm::{AnnValue, Annotation, Arg, ClassDecl, ClassKind, FnDecl};
use crate::lang::lexer::lex;
use crate::lang::typeexpr::{Ty, TyKind};
use crate::resolve::{Classes, Config, Folder, Index, scalar};

/// Where a handler argument's value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A `{brace}` in the path.
    Path,
    /// The query string: `@RequestParam`, and a bare value such as `int page`.
    Query,
    /// `@RequestHeader`.
    Header,
    /// `@CookieValue`.
    Cookie,
    /// `@RequestBody`: the whole body, decoded as JSON.
    Body,
    /// `@RequestPart`, or a form field bound by name.
    Form,
    /// An unannotated object: Spring fills its fields from the request, so it is not one parameter.
    Model,
}

impl Source {
    /// One word for a reader: `path`, `query`, `body`. Not the OpenAPI `in:` spelling — a body is a
    /// request body there, and a form is a media type with fields.
    pub fn label(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Query => "query",
            Self::Header => "header",
            Self::Cookie => "cookie",
            Self::Body => "body",
            Self::Form => "form",
            Self::Model => "model",
        }
    }
}

/// One argument a handler takes, as the framework binds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// What the request calls it: the annotation's own name wins over the argument's.
    pub name: String,
    pub source: Source,
    /// The type as written. `None` only when the source declares none.
    pub ty: Option<Ty>,
    /// Whether a request without it is a bad request.
    pub required: bool,
    /// The value used when the request omits it: `@RequestParam(defaultValue = "10")`.
    pub default: Option<String>,
    /// What the author says it is, from the doc tag, `@Parameter`, or nothing.
    pub description: Option<String>,
    /// The annotations written on the argument, so the document can ask what they say: `@Schema`,
    /// the validation constraints, `@Parameter(example = …)`.
    pub anns: Vec<Annotation>,
    /// `@Parameter(deprecated)` or `@Deprecated`: the caller should not use it any more.
    pub deprecated: bool,
    /// A value written for it: `@Parameter(example = "42")`.
    pub example: Option<String>,
}

/// One HTTP endpoint, as written in the source that declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// Which framework declared it: `Spring`, `JAX-RS`, later `Feign`.
    pub framework: &'static str,
    /// Project-relative file the handler is declared in.
    pub file: String,
    /// Which module's import target this endpoint belongs to: the class doc's `@module`, else the
    /// source module its file sits in (`resolve::module_of`). See `apifox::ModuleTarget`.
    pub module: String,
    /// Qualified name of the controller type.
    pub class: String,
    /// Handler method name.
    pub function: String,
    /// HTTP method, or `None` when the mapping answers any verb.
    pub method: Option<String>,
    /// Full path, with the class prefix and braces for variables: `/user/{id}`.
    pub path: String,
    /// Zero-based line of the handler declaration.
    pub line: u32,
    /// First doc line: the name a reader gives this endpoint.
    pub summary: Option<String>,
    /// What the endpoint does: the doc comment's own paragraphs, or `@Operation(description)`.
    pub description: Option<String>,
    /// Where it groups in a reader's tree. Empty: the controller's own name.
    pub tags: Vec<String>,
    /// A stable id the source names: `@Operation(operationId)`.
    pub operation_id: Option<String>,
    /// The source says callers should stop using it: `@Deprecated`, `@Operation(deprecated)`.
    pub deprecated: bool,
    /// The other status codes the handler declares, as (`"404"`, "未找到").
    pub responses: Vec<(String, String)>,
    /// `params` conditions, as written.
    pub params: Vec<String>,
    /// `headers` conditions, as written.
    pub headers: Vec<String>,
    /// `consumes`, as written.
    pub consumes: Vec<String>,
    /// `produces`, as written.
    pub produces: Vec<String>,
    /// The handler's arguments, as the framework binds them. Empty for a handler that takes none.
    pub args: Vec<Param>,
    /// What the handler returns, as written: the body a caller reads.
    pub returns: Option<Ty>,
    /// The type `returns` was written in, when that is not the handler's own class: a handler that
    /// says `= service.add(dto)` names its answer in the service, whose imports say what `R` is.
    pub returns_in: Option<String>,
    /// Text we could not read — an unfoldable constant, a `${…}` with no value. The route is still
    /// shown with these, so nothing disappears silently and nothing is invented.
    pub unresolved: Vec<String>,
}

impl Route {
    /// What the endpoint is called in a list: `POST /user/{id}`, with the verb missing when there is one.
    pub fn display(&self) -> String {
        match &self.method {
            Some(m) => format!("{m} {}", self.path),
            None => self.path.clone(),
        }
    }
}

/// Every route the indexed sources declare, grouped by file and then by declaration.
pub fn scan(index: &Index, cfg: &mut Config) -> Vec<Route> {
    let classes = Classes::new(index);
    let mut out = Vec::new();
    for t in index.types() {
        let (Some(file), Some(class)) = (index.file(t), index.decl(t)) else {
            continue;
        };
        out.extend(spring::routes(&classes, cfg, t, file, class));
        if cfg.features.jaxrs {
            out.extend(jaxrs::routes(&classes, cfg, t, file, class));
        }
    }
    let mut out = declared_once(out, index);
    out.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)).then(a.path.cmp(&b.path)));
    out
}

/// A mapped interface and the class implementing it describe one endpoint, not two: the class is
/// what serves it, so its declaration wins and the interface's copy goes. Two unrelated classes on
/// the same route is a real conflict, so both stay. A class two frameworks both read is one endpoint
/// too, and Spring is the one asked first — a controller carrying `@Path` beside its mappings is
/// documented in both dialects, not served twice.
fn declared_once(routes: Vec<Route>, index: &Index) -> Vec<Route> {
    let mut keep: Vec<Route> = Vec::with_capacity(routes.len());
    for route in routes {
        if route.framework != "Spring" && keep.iter().any(|k| same_handler(k, &route) && k.class == route.class) {
            continue;
        }
        let same = keep
            .iter_mut()
            .find(|k| k.framework == route.framework && k.class != route.class && same_handler(k, &route));
        let Some(existing) = same else {
            keep.push(route);
            continue;
        };
        let (base, next) = (serves(index, &existing.class), serves(index, &route.class));
        if base && !next {
            // the concrete class was found first; this is the interface's copy of the same endpoint
        } else if !base && next {
            *existing = route;
        } else {
            keep.push(route);
        }
    }
    keep
}

/// Whether two routes are the same endpoint: the handler a project's own words give it, at the path
/// and verb it answers.
fn same_handler(a: &Route, b: &Route) -> bool {
    a.function == b.function && a.method == b.method && a.path == b.path
}

/// Whether a class is the one that answers HTTP: a plain type, not an interface a class implements.
fn serves(index: &Index, fqn: &str) -> bool {
    index.decl_of(fqn).is_none_or(|c| c.kind != ClassKind::Interface)
}

/// The class prefix and the method path, with exactly one `/` between them. A path of `/` adds
/// nothing, so `@RequestMapping("/api")` with `@GetMapping("/")` stays `/api`.
pub fn join(base: &str, path: &str) -> String {
    let b = normalize(base);
    let p = normalize(path);
    let p = p.strip_prefix('/').unwrap_or("");
    match (b == "/", p.is_empty()) {
        (true, true) => "/".to_string(),
        (true, false) => format!("/{p}"),
        (false, true) => b,
        (false, false) => format!("{b}/{p}"),
    }
}

/// A path as an endpoint names it: leading `/`, no doubled slash, no trailing one — except `/` itself.
pub fn normalize(path: &str) -> String {
    let mut out = String::new();
    for seg in path.split('/') {
        if seg.is_empty() {
            continue;
        }
        out.push('/');
        out.push_str(seg.trim());
    }
    if out.is_empty() { "/".to_string() } else { out }
}

/// Whether a path is worth a route at all: a bare `/` from an empty annotation is not, since the
/// class prefix already said where the endpoint lives.
pub fn is_blank(path: &str) -> bool {
    path.trim().is_empty() || path.trim() == "/"
}

/// Drops the segments a method path repeats from its class prefix: `@RequestMapping("/api/user")`
/// with `@PostMapping("/user/list")` is `/api/user/list`, not `/api/user/user/list`.
pub fn overlap(base: &str, path: &str) -> String {
    let (b, p) = (normalize(base), normalize(path));
    if b == "/" {
        return p;
    }
    if p == "/" {
        return b;
    }
    let bs: Vec<&str> = b.split('/').filter(|s| !s.is_empty()).collect();
    let ps: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let shared = (1..=bs.len().min(ps.len())).filter(|k| bs[bs.len() - k..] == ps[..*k]).max().unwrap_or(0);
    join(&b, &normalize(&ps[shared..].join("/")))
}

/// The names one framework's handler signatures are written with: which annotation binds an argument
/// to which part of the request, which types the container supplies, and which return type only
/// carries a body. Every framework is asked the same questions of a method; these tables are where
/// the answers differ.
pub(super) struct Bindings<'a> {
    /// Annotation simple name, and the request part it reads.
    pub sources: &'a [(&'a str, Source)],
    /// Annotation that says the container hands the value over whatever its type: JAX-RS's `@Context`.
    pub supplied: Option<&'a str>,
    /// Argument types the handler is handed rather than the request carries: not part of the contract.
    pub injected: &'a [&'a str],
    /// An argument no annotation names: the whole body for JAX-RS. `None` asks the argument's own
    /// type, which is what Spring does.
    pub bare: Option<Source>,
    /// Return types that carry a body rather than being one.
    pub wrapped: &'a [&'a str],
}

/// What the API annotations say about an endpoint, over the words the doc comment carries. The 3.x
/// and the 2.0 spelling answer to their own switch: a project that turned one off is read by the other
/// alone, and `@Deprecated` and a doc comment belong to neither of them.
#[derive(Clone, Default)]
pub(super) struct Told {
    pub summary: Option<String>,
    pub description: Option<String>,
    pub operation_id: Option<String>,
    pub tags: Vec<String>,
    pub deprecated: bool,
    /// `@Operation(hidden = true)`, `@Hidden`, `@ApiIgnore`: the endpoint is not part of the API.
    pub drop: bool,
    /// The status codes the handler declares beside 200, as (`"404"`, "未找到").
    pub responses: Vec<(String, String)>,
}

impl Told {
    /// What the class says about every endpoint it holds.
    pub(super) fn on(class: &ClassDecl, f: &Features) -> Self {
        let mut out = Self::default();
        for a in &class.anns {
            match a.simple() {
                "Tag" if f.swagger3 => push(&mut out.tags, a.str_arg("name")),
                "Api" if f.swagger2 => {
                    let listed = a.list_arg("tags");
                    if listed.is_empty() {
                        push(&mut out.tags, a.str_arg("value"));
                    } else {
                        out.tags = listed;
                    }
                }
                // A class the source hides serves nothing a document should show.
                "ApiIgnore" if f.swagger2 => out.drop = true,
                _ => {}
            }
        }
        // No `@Tag`/`@Api` to name the group: the class's own doc comment does, which is what a team
        // writes when it documents the controller in Chinese rather than annotating it.
        if out.tags.is_empty() {
            push(&mut out.tags, class.summary().map(str::to_string));
        }
        out
    }

    /// Adds what the handler itself says, which answers for one endpoint only.
    pub(super) fn merge(&mut self, fun: &FnDecl, f: &Features) {
        for a in &fun.anns {
            self.read(a, f);
        }
    }

    fn read(&mut self, a: &Annotation, f: &Features) {
        match a.simple() {
            "Operation" if f.swagger3 => {
                self.summary = a.str_arg("summary").or(self.summary.take());
                self.description = a.str_arg("description").or(self.description.take());
                self.operation_id = a.str_arg("operationId").or(self.operation_id.take());
                let listed = a.list_arg("tags");
                if !listed.is_empty() {
                    self.tags = listed;
                }
                self.deprecated |= a.bool_arg("deprecated") == Some(true);
                self.drop |= a.bool_arg("hidden") == Some(true);
            }
            "ApiOperation" if f.swagger2 => {
                self.summary = a.str_arg("value").or_else(|| a.str_arg("summary")).or(self.summary.take());
                self.description = a.str_arg("notes").or(self.description.take());
                self.operation_id = a.str_arg("nickname").or(self.operation_id.take());
                let listed = a.list_arg("tags");
                if !listed.is_empty() {
                    self.tags = listed;
                }
                self.drop |= a.bool_arg("hidden") == Some(true);
            }
            "Hidden" if f.swagger3 => self.drop = true,
            "ApiIgnore" if f.swagger2 => self.drop = true,
            "Deprecated" => {
                self.deprecated = true;
                // Kotlin's `@Deprecated("该接口已废弃")` says why; a reader of a deprecated endpoint
                // is exactly the person who needs that sentence.
                if let Some(marked) = a.str_arg("message").or_else(|| a.str_arg("value")).filter(|t| !t.is_empty()) {
                    self.description = Some(match self.description.take() {
                        Some(old) => format!("{old}\n\n已废弃：{marked}"),
                        None => marked,
                    });
                }
            }
            // Both dialects write this name, and the 2.0 spelling of the code is `code`/`message`.
            "ApiResponse" if f.swagger3 || f.swagger2 => self.answer(a),
            // `@ApiResponses({@ApiResponse(…), …})`: the answers are written inside.
            "ApiResponses" if f.swagger3 || f.swagger2 => {
                for inner in nested(a) {
                    self.answer(&inner);
                }
            }
            _ => {}
        }
    }

    fn answer(&mut self, a: &Annotation) {
        let code = a
            .str_arg("responseCode")
            .or_else(|| a.arg("code").map(|v| v.raw().trim_matches('"').to_string()))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "default".to_string());
        let text = a.str_arg("description").or_else(|| a.str_arg("message")).unwrap_or_default();
        self.responses.push((code, text));
    }
}

/// Adds a name to a list that says nothing twice.
/// Adds a name to a list that says nothing twice.
fn push(into: &mut Vec<String>, one: Option<String>) {
    if let Some(one) = one.filter(|n| !n.is_empty())
        && !into.contains(&one)
    {
        into.push(one);
    }
}

/// The annotations written as an argument of another one. The lexer leaves the `@` out of an
/// expression, so the text is read back as the annotation it was.
fn nested(a: &Annotation) -> Vec<Annotation> {
    let mut out = Vec::new();
    for arg in &a.args {
        let mut texts = Vec::new();
        collect(&arg.value, &mut texts);
        for text in texts {
            let written = format!("@{text}");
            let lexed = lex(&written, false);
            out.extend(annotations(&lexed.ts, 0).0);
        }
    }
    out
}

fn collect(value: &AnnValue, into: &mut Vec<String>) {
    match value {
        AnnValue::Expr(text) if !text.trim().is_empty() => into.push(text.trim().to_string()),
        AnnValue::Array(items) => items.iter().for_each(|v| collect(v, into)),
        _ => {}
    }
}

/// What a handler takes and what it gives back: read once per handler, as the conditions are, since
/// none of it depends on which path or verb answered.
pub(super) fn signature(
    classes: &Classes<'_>,
    cfg: &mut Config,
    b: &Bindings,
    file: &FileModel,
    ty: &str,
    f: &FnDecl,
) -> (Vec<Param>, Option<Ty>, Option<String>) {
    let args = f.params.iter().filter_map(|a| param(classes, cfg, b, file, ty, a, f.doc.as_ref())).collect();
    let told: Option<(Ty, Option<String>)> = f
        .ret
        .clone()
        .map(|ret| (ret, None))
        .or_else(|| inferred(classes, file, ty, f).map(|(ret, at)| (ret, Some(at))));
    (args, told.as_ref().and_then(|(ret, _)| returns(Some(ret), b)), told.and_then(|(_, at)| at))
}

/// One argument: where its value comes from, and what it holds. `None` when the container supplies it,
/// when the project's rules drop it, or when there is nothing to name it by.
fn param(
    classes: &Classes<'_>,
    cfg: &mut Config,
    b: &Bindings,
    file: &FileModel,
    ty: &str,
    arg: &Arg,
    doc: Option<&Doc>,
) -> Option<Param> {
    let written = arg.ty.as_ref()?;
    if b.supplied.is_some_and(|ann| arg.has_ann(ann)) || b.injected.iter().any(|name| written.is(name)) {
        return None;
    }
    let binding = b.sources.iter().find(|(name, _)| arg.has_ann(name));
    let ann = binding.and_then(|(name, _)| arg.ann(name));
    let told = Spoken::of(&arg.anns, &cfg.features);
    if told.drop {
        return None;
    }
    let source = match binding {
        Some((_, source)) => *source,
        None => match b.bare {
            Some(source) => source,
            None => guess(classes, file, ty, written),
        },
    };
    // The request's name: the annotation says it when the source spells one, as `@RequestParam("sortBy")`
    // and Kotlin's `@RequestParam("sortBy") sortBy: String` both do.
    let name = ann
        .and_then(|a| a.str_arg("name").or_else(|| a.str_arg("value")))
        .or(told.name)
        .or_else(|| arg.name.clone())
        .filter(|n| !n.is_empty())?;
    let site = Site::new(&file.path, ty, &name, &arg.anns);
    if cfg.book.is_ignored(What::Param, &site, false) {
        return None;
    }
    let default = ann.and_then(|a| a.str_arg("defaultValue")).or(told.default).filter(|d| !d.is_empty());
    Some(Param {
        required: match source {
            Source::Model => false,
            _ => {
                default.is_none()
                    && told.required.unwrap_or_else(|| ann.and_then(|a| a.bool_arg("required")).unwrap_or(true))
            }
        },
        description: told.description.or_else(|| doc.and_then(|d| documented(d, &name))),
        name,
        source,
        ty: Some(written.clone()),
        default,
        anns: arg.anns.clone(),
        deprecated: told.deprecated,
        example: told.example,
    })
}

/// What an argument the framework does not name holds, read off its own type: a plain value is one
/// request field, an upload is a part, an enum is bound from a field by name, and anything else is an
/// object the framework builds out of the request — a model, not a parameter.
fn guess(classes: &Classes<'_>, file: &FileModel, ty: &str, written: &Ty) -> Source {
    if scalar(written.base_simple()) {
        Source::Query
    } else if written.is("MultipartFile") {
        Source::Form
    } else if declares_enum(classes, file, ty, written) {
        Source::Query
    } else {
        Source::Model
    }
}

/// What the API annotations say about one argument, beside what binds it: `@Parameter` and its 2.0
/// spelling `@ApiParam`, and the marks that take the argument out of the endpoint.
#[derive(Default)]
struct Spoken {
    name: Option<String>,
    description: Option<String>,
    required: Option<bool>,
    example: Option<String>,
    default: Option<String>,
    deprecated: bool,
    drop: bool,
}

impl Spoken {
    fn of(anns: &[Annotation], f: &Features) -> Self {
        let mut out = Self::default();
        for a in anns {
            match a.simple() {
                "Parameter" if f.swagger3 => {
                    out.name = a.str_arg("name").or_else(|| out.name.take());
                    out.description = a.str_arg("description").or_else(|| out.description.take());
                    out.required = a.bool_arg("required").or(out.required);
                    out.example = a.str_arg("example").or_else(|| out.example.take());
                    out.deprecated |= a.bool_arg("deprecated") == Some(true);
                    out.drop |= a.bool_arg("hidden") == Some(true);
                }
                "ApiParam" if f.swagger2 => {
                    out.description = a.str_arg("value").or_else(|| out.description.take());
                    out.required = a.bool_arg("required").or(out.required);
                    out.example = a.str_arg("example").or_else(|| out.example.take());
                    out.default = a.str_arg("defaultValue").or_else(|| out.default.take());
                    out.drop |= a.bool_arg("hidden") == Some(true);
                }
                "Hidden" if f.swagger3 => out.drop = true,
                "ApiIgnore" if f.swagger2 => out.drop = true,
                "Deprecated" => out.deprecated = true,
                _ => {}
            }
        }
        out
    }
}

/// The `@param` line describing one argument.
fn documented(doc: &Doc, name: &str) -> Option<String> {
    doc.params().into_iter().find(|(named, _)| named == name).map(|(_, text)| text).filter(|text| !text.is_empty())
}

/// Whether a type is one the project writes as an enum: Spring binds it from a request field by name,
/// so an unannotated argument of one is a parameter.
fn declares_enum(classes: &Classes<'_>, file: &FileModel, enclosing: &str, written: &Ty) -> bool {
    let name = written.base_simple();
    !name.is_empty()
        && classes.at(&classes.resolve(file, enclosing, name).fqn).is_some_and(|d| d.class.kind == ClassKind::Enum)
}

/// `fun addOrUpdate(dto: D) = assetService.addOrUpdate(dto)` says no return type: the answer is on
/// the declaration the body calls, so it is read from there, together with where it was written. One
/// hop only — a property of the controller whose type the project writes, and the same-named function
/// on it. A body that is not a single call, a receiver the class does not hold and a target that
/// declares nothing leave the handler unknown rather than guessed.
fn inferred(classes: &Classes<'_>, file: &FileModel, enclosing: &str, f: &FnDecl) -> Option<(Ty, String)> {
    if f.ret.is_some() {
        return None;
    }
    let (recv, name, arity) = call(f.body.as_deref()?)?;
    let owner = match recv {
        None => enclosing.to_string(),
        Some("this") => enclosing.to_string(),
        Some(field) => {
            let held = classes.at(enclosing)?.class.props().find(|p| p.name == field)?.ty.clone()?;
            classes.resolve(file, enclosing, held.base_simple()).fqn
        }
    };
    let chain = classes.at(&owner).map(|d| classes.supers(&d)).unwrap_or_default();
    chain.iter().find_map(|here| {
        here.class
            .fns()
            .find(|g| g.name == name && g.params.len() == arity)
            .and_then(|g| g.ret.clone())
            .filter(|ret| !empty(ret))
            .map(|ret| (ret, here.fqn.to_string()))
    })
}

/// The function a one-expression body calls: its receiver (`None` for a bare call), its name and how
/// many arguments it passes. Anything beyond a single trailing call is not a shape worth reading.
fn call(body: &str) -> Option<(Option<&str>, &str, usize)> {
    let text = body.trim();
    let open = text.find('(')?;
    let callee = text[..open].trim();
    let close = matching(text, open)?;
    if text[close + 1..].trim() != "" {
        return None;
    }
    let (recv, name) = match callee.rsplit_once('.') {
        Some((head, tail)) => (Some(head.trim()), tail.trim()),
        None => (None, callee),
    };
    if name.is_empty()
        || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
        || name.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let inside = &text[open + 1..close];
    let arity = if inside.trim().is_empty() { 0 } else { split_args(inside) };
    Some((recv.filter(|r| !r.is_empty() && !r.contains('.')), name, arity))
}

/// Index of the bracket closing the one at `open`.
fn matching(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut out = None;
    for (i, c) in text.char_indices().skip(open) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    out = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    out
}

/// Top-level commas in an argument list, plus one.
fn split_args(inside: &str) -> usize {
    let mut depth = 0usize;
    let mut out = 1usize;
    for c in inside.chars() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => out += 1,
            _ => {}
        }
    }
    out
}

/// What the handler hands back: the body a caller reads, with a transport wrapper stepped through and
/// nothing at all when the method answers nothing, however it spells that or what carries it.
fn returns(ret: Option<&Ty>, b: &Bindings) -> Option<Ty> {
    let ret = ret?;
    if empty(ret) {
        return None;
    }
    let inner = match &ret.kind {
        TyKind::Name { args, .. } if args.len() == 1 && b.wrapped.iter().any(|name| ret.is(name)) => {
            Some(args[0].clone())
        }
        _ => None,
    };
    let held = inner.unwrap_or_else(|| ret.clone());
    (!empty(&held)).then_some(held)
}

/// A handler that answers nothing: no body, Kotlin's `Unit`, the placeholder a wrapper holds when
/// nothing sits inside it, or a callback rather than a value.
fn empty(ty: &Ty) -> bool {
    matches!(ty.kind, TyKind::Function { .. }) || ["void", "Void", "Unit", "Nothing"].iter().any(|n| ty.is(n))
}

/// The module prefix `class.prefix.path` names, already expanded against `application.yml`.
pub(super) fn prefix(cfg: &mut Config, path: &str) -> Option<(String, Vec<String>)> {
    cfg.prefix_path(path).filter(|p| !p.text.is_empty()).map(|p| (normalize(&p.text), p.unresolved))
}

/// The module a class says it belongs to: `@module 归属项目` in its doc comment, which is how a team
/// groups endpoints by product rather than by the directory they were written in.
pub(super) fn named_module(class: &ClassDecl) -> Option<String> {
    class
        .doc
        .as_ref()
        .and_then(|doc| doc.tag("module"))
        .map(str::trim)
        // Written both ways in the wild: `@module 名字` and `@module [名字]`.
        .map(|name| name.strip_suffix(']').unwrap_or(name))
        .map(|name| name.strip_prefix('[').unwrap_or(name))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Fills `${…}` in a folded path, keeping whatever it could not answer.
pub(super) fn filled(cfg: &Config, module: &str, path: String, mut raw: Vec<String>) -> (String, Vec<String>) {
    if path.contains("${") {
        let filled = cfg.expand(module, &path);
        raw.extend(filled.unresolved);
        (normalize(&filled.text), raw)
    } else {
        (normalize(&path), raw)
    }
}

/// The strings a mapping's `value`/`path` names, and the text behind any item that stayed a constant
/// we could not fold.
pub(super) fn mapped(
    fold: &Folder<'_>,
    file: &FileModel,
    enclosing: &str,
    ann: &Annotation,
) -> Vec<(String, Vec<String>)> {
    written(ann)
        .into_iter()
        .filter_map(|item| match fold.string(file, enclosing, item) {
            // Folded, `""` included: an empty item of `{"", "/new"}` is the class path itself.
            Some(text) => Some((text, Vec::new())),
            None => (!item.raw().is_empty()).then(|| (String::new(), vec![item.raw()])),
        })
        .collect()
}

/// What a mapping paths to: `value = {…}`/`path = {…}`, or every positional argument — teams write
/// `@GetMapping(A, A + "/by-id/{id}")` when one endpoint answers two paths.
fn written(ann: &Annotation) -> Vec<&AnnValue> {
    match ann.args.iter().find(|a| matches!(a.name.as_deref(), Some("value") | Some("path"))) {
        Some(arg) => values(&arg.value),
        None => ann.args.iter().filter(|a| a.name.is_none()).flat_map(|a| values(&a.value)).collect(),
    }
}

/// An argument as items: `{"a", "b"}` is two, `"a"` is one.
pub(super) fn values(value: &AnnValue) -> Vec<&AnnValue> {
    match value {
        AnnValue::Array(items) => items.iter().collect(),
        single => vec![single],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_join_with_one_slash() {
        assert_eq!(join("/api/", "/user"), "/api/user");
        assert_eq!(join("", "/user"), "/user");
        assert_eq!(join("/api", ""), "/api");
        assert_eq!(join("", ""), "/");
        assert_eq!(normalize("/a//b/"), "/a/b");
        assert_eq!(normalize("  "), "/");
    }

    #[test]
    fn a_repeated_prefix_is_written_once() {
        assert_eq!(overlap("/user", "/user/add"), "/user/add");
        assert_eq!(overlap("/api/user", "/add"), "/api/user/add");
        assert_eq!(overlap("/api", "/api"), "/api");
        assert_eq!(overlap("/api/user", "/user/list"), "/api/user/list");
    }
}
