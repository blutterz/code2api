//! JAX-RS resources read as routes: Quarkus, Jersey, RESTEasy, and the `jakarta.ws.rs` they speak now.
//!
//! A resource is a class carrying `@Path` — its own or a base's — and an endpoint is a method on it
//! carrying a verb. Where Spring puts the verb inside the mapping (`@GetMapping`), JAX-RS writes the
//! verb alone and the path apart, so the crossing differs; everything else about a handler — its
//! arguments, what it returns, what `@Operation` says over the doc comment — is read by the code
//! Spring uses, so the two frameworks cannot drift apart on what an endpoint is worth.

use super::{Bindings, Route, Source, Told, filled, join, mapped, named_module, prefix, signature};
use crate::config::{Site, What};
use crate::lang::FileModel;
use crate::lang::jvm::{Annotation, ClassDecl, ClassKind, FnDecl};
use crate::lang::typeexpr::Ty;
use crate::resolve::{Classes, Config, Decl, Folder, TypeRef, module_of};

/// The verbs, each its own annotation.
const VERBS: &[&str] = &["GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "PATCH"];

/// The annotation that fixes where an argument comes from, and the source it means. OpenAPI 3 has no
/// matrix position, so `@MatrixParam` is filed under query: a reader still sees the parameter, which
/// is what the annotation was written for.
const BINDINGS: &[(&str, Source)] = &[
    ("PathParam", Source::Path),
    ("QueryParam", Source::Query),
    ("MatrixParam", Source::Query),
    ("HeaderParam", Source::Header),
    ("CookieParam", Source::Cookie),
    ("FormParam", Source::Form),
    ("BeanParam", Source::Model),
];

/// What the container hands a resource method rather than the request carrying it. `@Context` says so
/// outright; these names catch the types a JAX-RS method takes it by, annotated or not.
const INJECTED: &[&str] = &[
    "UriInfo",
    "SecurityContext",
    "Providers",
    "Request",
    "ResourceInfo",
    "ResourceContext",
    "ApplicationRequest",
    "HttpHeaders",
    "HttpServletRequest",
    "HttpServletResponse",
    "ServletRequest",
    "ServletResponse",
];

/// JAX-RS's own spellings of the questions every handler is asked. An argument no annotation names is
/// the body: that is what the specification makes a lone unannotated parameter.
const JAXRS: Bindings<'static> = Bindings {
    sources: BINDINGS,
    supplied: Some("Context"),
    injected: INJECTED,
    bare: Some(Source::Body),
    wrapped: &["CompletionStage", "CompletableFuture"],
};

/// Media types written as the API's own constants: `MediaType.APPLICATION_JSON` lives in the JAX-RS
/// jar rather than the project, so folding the source cannot reach it. An empty answer says nothing a
/// reader gains from, which is what `*/*` means.
const MEDIA: &[(&str, &str)] = &[
    ("APPLICATION_JSON", "application/json"),
    ("APPLICATION_JSON_UTF8", "application/json"),
    ("APPLICATION_JSON_PATCH_JSON", "application/json-patch+json"),
    ("APPLICATION_PROBLEM_JSON", "application/problem+json"),
    ("APPLICATION_XML", "application/xml"),
    ("APPLICATION_PROBLEM_XML", "application/problem+xml"),
    ("APPLICATION_SVG_XML", "application/svg+xml"),
    ("APPLICATION_FORM_URLENCODED", "application/x-www-form-urlencoded"),
    ("MULTIPART_FORM_DATA", "multipart/form-data"),
    ("APPLICATION_OCTET_STREAM", "application/octet-stream"),
    ("TEXT_PLAIN", "text/plain"),
    ("TEXT_HTML", "text/html"),
    ("TEXT_XML", "text/xml"),
    ("IMAGE_PNG", "image/png"),
    ("IMAGE_JPEG", "image/jpeg"),
    ("IMAGE_GIF", "image/gif"),
    ("WILDCARD", "*/*"),
];

/// The routes one indexed type declares as a JAX-RS resource. Most types are not resources.
pub fn routes<'a>(
    classes: &Classes<'a>,
    cfg: &mut Config,
    t: &TypeRef,
    file: &'a FileModel,
    class: &'a ClassDecl,
) -> Vec<Route> {
    if !matches!(class.kind, ClassKind::Class | ClassKind::Interface | ClassKind::Object) {
        return Vec::new();
    }
    let fold = Folder::new(classes);
    // A resource says where it lives. A base saying so is enough — that is how an interface-first API
    // is written. A method with `@Path` under a class that has none is a sub-resource locator rather
    // than an endpoint, so it stays out instead of inventing a prefix for it.
    let chain = classes.at(&t.fqn).map(|d| classes.supers(&d)).unwrap_or_default();
    let Some(holder) = chain.iter().find(|d| d.class.has_ann("Path")) else {
        return Vec::new();
    };
    let site = Site::new(&file.path, &t.fqn, &class.name, &class.anns);
    if cfg.book.is_ignored(What::Class, &site, class.is_ignored()) {
        return Vec::new();
    }

    let mut bases: Vec<(String, Vec<String>)> = holder
        .class
        .ann("Path")
        .map(|ann| mapped(&fold, holder.file, holder.fqn, ann))
        .unwrap_or_default()
        .into_iter()
        .map(|(path, raw)| filled(cfg, &module_of(&holder.file.path), path, raw))
        .collect();
    if bases.is_empty() {
        bases.push((String::new(), Vec::new()));
    }

    let scope = Scope {
        prefix: prefix(cfg, &file.path),
        bases,
        consumes: declared(&fold, &chain, "Consumes"),
        produces: declared(&fold, &chain, "Produces"),
        module: named_module(class).unwrap_or_else(|| module_of(&file.path)),
    };

    let mut out = Vec::new();
    let told = Told::on(class, &cfg.features);
    for f in class.fns() {
        let site = Site::new(&file.path, &t.fqn, &f.name, &f.anns);
        if !f.is_public() || cfg.book.is_ignored(What::Method, &site, f.is_ignored()) {
            continue;
        }
        if !VERBS.iter().any(|v| f.has_ann(v)) {
            continue;
        }
        let mut told = told.clone();
        told.merge(f, &cfg.features);
        if told.drop {
            continue;
        }
        out.extend(endpoints(&fold, cfg, &scope, &told, file, t, f));
    }
    out
}

/// Where a resource's endpoints live, read once per type: the module prefix, the paths its class
/// carries and the media types it answers with, crossed with each handler's own verb and path.
struct Scope {
    prefix: Option<(String, Vec<String>)>,
    bases: Vec<(String, Vec<String>)>,
    /// What the resource consumes and produces, with the text that could not be read beside it: the
    /// method that writes its own list replaces these rather than adding to them.
    consumes: (Vec<String>, Vec<String>),
    produces: (Vec<String>, Vec<String>),
    module: String,
}

/// One handler: its verbs, its own path and the class's crossed into the paths it answers.
fn endpoints(
    fold: &Folder<'_>,
    cfg: &mut Config,
    scope: &Scope,
    told: &Told,
    file: &FileModel,
    t: &TypeRef,
    f: &FnDecl,
) -> Vec<Route> {
    let verbs: Vec<String> = VERBS.iter().filter(|v| f.has_ann(v)).map(|v| (*v).to_string()).collect();
    let module = module_of(&file.path);
    let mut paths: Vec<(String, Vec<String>)> = f
        .ann("Path")
        .map(|ann| mapped(fold, file, &t.fqn, ann))
        .unwrap_or_default()
        .into_iter()
        .map(|(path, raw)| filled(cfg, &module, path, raw))
        .collect();
    // A verb with no `@Path` of its own: the resource's path is the whole path.
    if paths.is_empty() {
        paths.push((String::new(), Vec::new()));
    }
    let consumes = match f.ann("Consumes") {
        Some(ann) => read_media(fold, file, &t.fqn, Some(ann)),
        None => scope.consumes.clone(),
    };
    let produces = match f.ann("Produces") {
        Some(ann) => read_media(fold, file, &t.fqn, Some(ann)),
        None => scope.produces.clone(),
    };
    let (args, returns, answered) = signature(fold.classes(), cfg, &JAXRS, file, &t.fqn, f);
    let (produces, produces_raw) = produces;
    let (consumes, consumes_raw) = consumes;
    let mut out = Vec::new();
    for verb in verbs {
        for base in &scope.bases {
            for (path, unresolved) in &paths {
                let named = join(&base.0, path);
                let full = match &scope.prefix {
                    Some(p) => join(&p.0, &named),
                    None => named.clone(),
                };
                let mut missing = consumes_raw.clone();
                missing.extend(produces_raw.iter().cloned());
                if let Some(p) = &scope.prefix {
                    missing.extend(p.1.iter().cloned());
                }
                missing.extend(base.1.iter().cloned());
                missing.extend(unresolved.iter().cloned());
                let site = Site { path: &file.path, ty: &t.fqn, name: &f.name, anns: &f.anns, route: Some(&full) };
                // A rule may name the path with or without the module prefix; both are honest answers.
                let short = Site { route: Some(&named), ..site };
                if cfg.book.is_ignored(What::Path, &site, false)
                    || (full != named && cfg.book.is_ignored(What::Path, &short, false))
                {
                    continue;
                }
                out.push(Route {
                    framework: "JAX-RS",
                    file: file.path.clone(),
                    module: scope.module.clone(),
                    class: t.fqn.clone(),
                    function: f.name.clone(),
                    method: Some(verb.clone()),
                    path: full,
                    line: f.line,
                    summary: told.summary.clone().or_else(|| f.summary().map(str::to_string)),
                    description: told
                        .description
                        .clone()
                        .or_else(|| f.doc.as_ref().map(|d| d.body.clone()).filter(|text| !text.is_empty())),
                    tags: told.tags.clone(),
                    operation_id: told.operation_id.clone(),
                    deprecated: told.deprecated,
                    responses: told.responses.clone(),
                    params: Vec::new(),
                    headers: Vec::new(),
                    consumes: consumes.clone(),
                    produces: produces.clone(),
                    args: args.clone(),
                    returns: opaque(returns.clone()),
                    returns_in: answered.clone(),
                    unresolved: missing,
                });
            }
        }
    }
    out
}

/// What the resource consumes or produces, from the nearest declaration that writes it: a base's
/// `@Produces` answers for the resource that does not write its own.
fn declared(fold: &Folder<'_>, chain: &[Decl<'_>], name: &str) -> (Vec<String>, Vec<String>) {
    match chain.iter().find_map(|d| d.class.ann(name).map(|ann| (d, ann))) {
        Some((decl, ann)) => read_media(fold, decl.file, decl.fqn, Some(ann)),
        None => (Vec::new(), Vec::new()),
    }
}

/// What one `@Produces`/`@Consumes` says: the media types a document should list, and the items that
/// stayed unreadable so the route can say so rather than leaving them out.
fn read_media(
    fold: &Folder<'_>,
    file: &FileModel,
    enclosing: &str,
    ann: Option<&Annotation>,
) -> (Vec<String>, Vec<String>) {
    let Some(ann) = ann else { return (Vec::new(), Vec::new()) };
    let (mut types, mut unread) = (Vec::new(), Vec::new());
    for (text, raw) in mapped(fold, file, enclosing, ann) {
        if !text.is_empty() {
            push(&mut types, shaped(&text));
            continue;
        }
        // An item the folder could not fold: the API's own constants are answerable by name.
        for one in raw {
            match constant(&one) {
                Some(media) => push(&mut types, Some(media)),
                None => push(&mut unread, Some(one)),
            }
        }
    }
    (types, unread)
}

/// A media type as the document says it, without the `;charset=…` tail. `*/*` promises every type,
/// which is the same as naming none.
fn shaped(text: &str) -> Option<String> {
    let one = text.split(';').next().unwrap_or("").trim();
    (one != "*/*").then(|| one.to_string()).filter(|one| !one.is_empty())
}

/// The media type a constant stands for, by the name it ends with: `MediaType.APPLICATION_JSON` and a
/// project's `MyTypes.APPLICATION_JSON` both say JSON.
fn constant(raw: &str) -> Option<String> {
    let tail = raw.trim().rsplit('.').next()?;
    MEDIA.iter().find(|(name, _)| *name == tail).and_then(|(_, media)| shaped(media))
}

/// Adds a text to a list that says nothing twice.
fn push(into: &mut Vec<String>, one: Option<String>) {
    if let Some(one) = one.filter(|n| !n.is_empty())
        && !into.contains(&one)
    {
        into.push(one);
    }
}

/// What the handler hands back, past the answers the source does not name: `Response` is a builder the
/// container turns into whatever the method put in it, so nothing here says what a caller reads.
fn opaque(returns: Option<Ty>) -> Option<Ty> {
    returns.filter(|ret| !matches!(ret.base_simple(), "Response" | "ResponseBuilder"))
}
