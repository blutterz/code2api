//! Spring's mapping annotations read as routes.
//!
//! A controller is a class annotated `@RestController`/`@Controller` — or one that merely carries
//! mapping annotations, which is how mapped interfaces and inherited bases look. An endpoint's path
//! is written in three places at once: the module's `class.prefix.path`, the class-level
//! `@RequestMapping`, and the method's own mapping. Each is folded against the project first, so
//! `@GetMapping(UserApi.LIST)` is the path the server answers rather than the name source wrote.

use super::{Bindings, Route, Source, Told, filled, join, mapped, normalize, overlap, signature, values};
use crate::config::{Site, What};
use crate::lang::FileModel;
use crate::lang::jvm::{Annotation, ClassDecl, ClassKind, FnDecl};
use crate::resolve::{Classes, Config, Decl, Folder, TypeRef, module_of};

/// Classes annotated with one of these serve HTTP, whether or not they also carry a mapping.
const CONTROLLERS: &[&str] = &["RestController", "Controller"];

/// Mapping annotations and the verb each one fixes. `None`: a `method` argument decides, its own or
/// the class's.
const MAPPINGS: &[(&str, Option<&str>)] = &[
    ("GetMapping", Some("GET")),
    ("PostMapping", Some("POST")),
    ("PutMapping", Some("PUT")),
    ("DeleteMapping", Some("DELETE")),
    ("PatchMapping", Some("PATCH")),
    ("RequestMapping", None),
];

/// The routes one indexed type declares. Most types are not controllers and return nothing.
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
    // Inherited mappings count: a `@RequestMapping` interface or base class is where teams put the prefix.
    let chain = classes.at(&t.fqn).map(|d| classes.supers(&d)).unwrap_or_default();
    if !is_controller(&chain) {
        return Vec::new();
    }
    let site = Site::new(&file.path, &t.fqn, &class.name, &class.anns);
    if cfg.book.is_ignored(What::Class, &site, class.is_ignored()) {
        return Vec::new();
    }

    // Where an endpoint lives: the class's own path, with the module's `class.prefix.path` in front
    // of it. The two stay apart until the route is built, because `ignore.path` is written both ways.
    let prefix = prefix(cfg, &file.path);
    let mut bases: Vec<(String, Vec<String>)> = Vec::new();
    let mut verbs: Vec<String> = Vec::new();
    for decl in &chain {
        let Some(ann) = decl.class.ann("RequestMapping") else { continue };
        for (path, raw) in mapped(&fold, decl.file, decl.fqn, ann) {
            bases.push(filled(cfg, &module_of(&decl.file.path), path, raw));
        }
        verbs = methods(ann);
        break;
    }
    if bases.is_empty() {
        bases.push((String::new(), Vec::new()));
    }

    // `x-processDuplicatedPaths` is how a project says its methods repeat the class prefix.
    let scope = Scope {
        prefix,
        bases,
        verbs,
        dedupe: duplicate_paths(cfg, &file.path),
        told: Told::on(class),
        module: named_module(class).unwrap_or_else(|| module_of(&file.path)),
    };
    let mut out = Vec::new();
    for f in class.fns() {
        let site = Site::new(&file.path, &t.fqn, &f.name, &f.anns);
        if !f.is_public() || cfg.book.is_ignored(What::Method, &site, f.is_ignored()) {
            continue;
        }
        out.extend(handlers(&fold, cfg, &scope, file, t, f));
    }
    out
}

/// Where a controller's endpoints live: the module prefix, the paths and verbs its class carries,
/// and whether its methods repeat the prefix. Read once per type, crossed with each handler's map.
struct Scope {
    prefix: Option<(String, Vec<String>)>,
    bases: Vec<(String, Vec<String>)>,
    verbs: Vec<String>,
    dedupe: bool,
    /// What the class's own annotations say about the endpoints it holds.
    told: Told,
    /// Which import target the controller's endpoints belong to: its `@module`, else its source module.
    module: String,
}

/// The module a controller says it belongs to: `@module 归属项目` in its class doc, which is how a
/// team groups endpoints by product rather than by the directory they were written in.
fn named_module(class: &ClassDecl) -> Option<String> {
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

/// One handler: its mapping annotations crossed with the paths its class carries.
fn handlers(
    fold: &Folder<'_>,
    cfg: &mut Config,
    scope: &Scope,
    file: &FileModel,
    t: &TypeRef,
    f: &FnDecl,
) -> Vec<Route> {
    let mut out = Vec::new();
    let module = module_of(&file.path);
    let mut told = scope.told.clone();
    told.merge(f);
    if told.drop {
        return out;
    }
    for map in f.anns.iter().filter_map(|a| mapping(fold.classes(), file, &t.fqn, a)) {
        let mut paths: Vec<(String, Vec<String>)> = mapped(fold, file, &t.fqn, map.written)
            .into_iter()
            .map(|(path, raw)| filled(cfg, &module, path, raw))
            .collect();
        // `@PostMapping` with no argument at all: the class path is the whole path.
        if paths.is_empty() {
            paths.push((String::new(), Vec::new()));
        }
        // Conditions say which request a mapping answers; they do not depend on the path, so they
        // are read once per handler and cloned into each route the base/path crossing yields.
        let conditions =
            ["params", "headers", "consumes", "produces"].map(|name| conditions(cfg, &module, map.written, name));
        let [params, headers, consumes, produces] = conditions;
        let (args, returns, answered) = signature(fold.classes(), cfg, &SPRING, file, &t.fqn, f);
        for verb in verbs(&map, &scope.verbs) {
            for base in &scope.bases {
                for (path, unresolved) in &paths {
                    let named = route_path(&base.0, path, scope.dedupe);
                    let full = match &scope.prefix {
                        Some(p) => join(&p.0, &named),
                        None => named.clone(),
                    };
                    let mut missing = Vec::new();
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
                        framework: "Spring",
                        file: file.path.clone(),
                        module: scope.module.clone(),
                        class: t.fqn.clone(),
                        function: f.name.clone(),
                        method: verb.clone(),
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
                        params: params.clone(),
                        headers: headers.clone(),
                        consumes: consumes.clone(),
                        produces: produces.clone(),
                        args: args.clone(),
                        returns: returns.clone(),
                        returns_in: answered.clone(),
                        unresolved: missing,
                    });
                }
            }
        }
    }
    out
}

/// Arguments the container hands the handler instead of the request carrying them: they belong to the
/// implementation, so the endpoint's contract does not mention them.
const INJECTED: &[&str] = &[
    "HttpServletRequest",
    "HttpServletResponse",
    "HttpSession",
    "ServletRequest",
    "ServletResponse",
    "WebRequest",
    "NativeWebRequest",
    "ServerHttpRequest",
    "ServerHttpResponse",
    "BindingResult",
    "Errors",
    "ValidateResult",
    "Model",
    "ModelMap",
    "RedirectAttributes",
    "ServletRequestAttributes",
    "Principal",
    "Locale",
    "TimeZone",
    "UriComponentsBuilder",
];

/// Wrappers that carry a body rather than being one: what the caller reads is what sits inside.
const WRAPPED: &[&str] = &["ResponseEntity", "HttpEntity", "Callable", "CompletableFuture", "CompletionStage"];

/// The annotation that fixes where an argument comes from, and the source it means.
const BINDINGS: &[(&str, Source)] = &[
    ("PathVariable", Source::Path),
    ("RequestBody", Source::Body),
    ("RequestPart", Source::Form),
    ("RequestHeader", Source::Header),
    ("CookieValue", Source::Cookie),
    ("RequestParam", Source::Query),
    ("ModelAttribute", Source::Model),
    // springdoc: an object argument whose fields *are* the query parameters.
    ("ParameterObject", Source::Model),
];

/// Spring's own spellings of the questions every handler is asked.
const SPRING: Bindings<'static> = Bindings { sources: BINDINGS, injected: INJECTED, wrapped: WRAPPED };

/// A mapping's `params`/`headers`/`consumes`/`produces` list, with `${…}` answered from the module.
fn conditions(cfg: &mut Config, module: &str, ann: &Annotation, name: &str) -> Vec<String> {
    ann.list_arg(name).into_iter().map(|v| cfg.expand(module, &v).text).collect()
}

/// Class path and method path — minus a prefix the method repeats when the project asks for it.
fn route_path(base: &str, path: &str, dedupe: bool) -> String {
    if dedupe { overlap(base, path) } else { join(base, path) }
}

/// The module prefix `class.prefix.path` names, already expanded against `application.yml`.
fn prefix(cfg: &mut Config, path: &str) -> Option<(String, Vec<String>)> {
    cfg.prefix_path(path).filter(|p| !p.text.is_empty()).map(|p| (normalize(&p.text), p.unresolved))
}

/// The verbs a mapping answers: one for `@GetMapping`, however many `method = {…}` names for
/// `@RequestMapping`, and one `None` when nothing fixes the verb and the route answers any of them.
fn verbs(map: &Map<'_>, inherited: &[String]) -> Vec<Option<String>> {
    if let Some(fixed) = MAPPINGS.iter().find(|(n, _)| *n == map.name).and_then(|(_, v)| *v) {
        return vec![Some(fixed.to_string())];
    }
    // As written on the handler, then on the mapping a custom annotation delegates to, then the
    // verbs its class fixes: a bare `@RequestMapping` answers what its class answers.
    let named = methods(map.written);
    let named = match named.is_empty() {
        true => methods(map.meta),
        false => named,
    };
    let named = match named.is_empty() {
        true => inherited.to_vec(),
        false => named,
    };
    if named.is_empty() {
        return vec![None];
    }
    named.into_iter().map(Some).collect()
}

/// A mapping's `method` items as verbs: `RequestMethod.GET` is a name rather than a string, so it is
/// read from the value's text and cut down to the verb itself.
fn methods(ann: &Annotation) -> Vec<String> {
    ann.arg("method")
        .map(values)
        .unwrap_or_default()
        .iter()
        .map(|v| {
            let written = v.as_string().unwrap_or_else(|| v.raw());
            written.trim().rsplit('.').next().unwrap_or("").trim().replace("::", "").to_uppercase()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// A mapping in effect on a declaration: what it maps to, and the annotations that say so.
struct Map<'a> {
    /// The mapping annotation's name — `GetMapping`, even when a custom annotation carried it.
    name: &'static str,
    /// As written on the declaration: where the path and conditions come from.
    written: &'a Annotation,
    /// The mapping annotation itself: where a `@RequestMapping`'s `method` comes from.
    meta: &'a Annotation,
}

/// Whether an annotation maps an endpoint. A custom annotation that carries `@GetMapping` maps the
/// same way, which is how teams write `@GetPage`.
fn mapping<'a>(classes: &Classes<'a>, file: &'a FileModel, enclosing: &str, ann: &'a Annotation) -> Option<Map<'a>> {
    if let Some((name, _)) = MAPPINGS.iter().find(|(n, _)| ann.is(n)) {
        return Some(Map { name, written: ann, meta: ann });
    }
    let decl = classes.at(&classes.resolve(file, enclosing, ann.simple()).fqn)?;
    if decl.class.kind != ClassKind::Annotation {
        return None;
    }
    let meta = decl.class.anns.iter().find(|a| MAPPINGS.iter().any(|(n, _)| a.is(n)))?;
    let (name, _) = MAPPINGS.iter().find(|(n, _)| meta.is(n))?;
    Some(Map { name, written: ann, meta })
}

/// Whether the type serves HTTP: by its own annotation or one it inherited. A bean with mapping
/// methods on it is not a controller, which is why the annotations rather than the methods decide.
fn is_controller(chain: &[Decl<'_>]) -> bool {
    chain.iter().any(|d| CONTROLLERS.iter().any(|n| d.class.has_ann(n)) || d.class.has_ann("RequestMapping"))
}

/// `x-processDuplicatedPaths`, from either rules file, spelled either way.
fn duplicate_paths(cfg: &mut Config, path: &str) -> bool {
    ["x-processDuplicatedPaths", "processDuplicatedPaths"]
        .iter()
        .any(|name| cfg.book.option(name, path).as_deref() == Some("true"))
}
