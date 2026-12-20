//! Routes: the endpoints a project's sources declare, read as the server would serve them.
//!
//! A framework module turns annotations into paths; the parts every framework shares — how a class
//! prefix and a method path join, how a path is normalised — live here so Spring, JAX-RS and Feign
//! cannot drift apart in what `/user/{id}` means.

pub mod spring;

use crate::lang::jvm::{Annotation, ClassKind};
use crate::lang::typeexpr::Ty;
use crate::resolve::{Classes, Config, Index};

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
    /// Which framework declared it: `Spring`, later `JaxRs`, `Feign`.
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
    }
    let mut out = declared_once(out, index);
    out.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)).then(a.path.cmp(&b.path)));
    out
}

/// A mapped interface and the class implementing it describe one endpoint, not two: the class is
/// what serves it, so its declaration wins and the interface's copy goes. Two unrelated classes on
/// the same route is a real conflict, so both stay.
fn declared_once(routes: Vec<Route>, index: &Index) -> Vec<Route> {
    let mut keep: Vec<Route> = Vec::with_capacity(routes.len());
    for route in routes {
        let same = keep.iter_mut().find(|k| {
            k.class != route.class && k.function == route.function && k.method == route.method && k.path == route.path
        });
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
