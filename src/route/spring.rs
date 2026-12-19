//! Spring's mapping annotations read as routes.
//!
//! A controller is a class annotated `@RestController`/`@Controller` — or one that merely carries
//! mapping annotations, which is how mapped interfaces and inherited bases look. An endpoint's path
//! is written in three places at once: the module's `class.prefix.path`, the class-level
//! `@RequestMapping`, and the method's own mapping. Each is folded against the project first, so
//! `@GetMapping(UserApi.LIST)` is the path the server answers rather than the name source wrote.

use super::{Route, join, normalize, overlap};
use crate::config::{Site, What};
use crate::lang::FileModel;
use crate::lang::jvm::{AnnValue, Annotation, ClassDecl, ClassKind, FnDecl};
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
    let scope = Scope { prefix, bases, verbs, dedupe: duplicate_paths(cfg, &file.path) };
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
                        class: t.fqn.clone(),
                        function: f.name.clone(),
                        method: verb.clone(),
                        path: full,
                        line: f.line,
                        summary: f.summary().map(str::to_string),
                        params: params.clone(),
                        headers: headers.clone(),
                        consumes: consumes.clone(),
                        produces: produces.clone(),
                        unresolved: missing,
                    });
                }
            }
        }
    }
    out
}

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

/// Fills `${…}` in a folded path, keeping whatever it could not answer.
fn filled(cfg: &Config, module: &str, path: String, mut raw: Vec<String>) -> (String, Vec<String>) {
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
fn mapped(fold: &Folder<'_>, file: &FileModel, enclosing: &str, ann: &Annotation) -> Vec<(String, Vec<String>)> {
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
fn values(value: &AnnValue) -> Vec<&AnnValue> {
    match value {
        AnnValue::Array(items) => items.iter().collect(),
        single => vec![single],
    }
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
