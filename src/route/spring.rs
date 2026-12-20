//! Spring's mapping annotations read as routes.
//!
//! A controller is a class annotated `@RestController`/`@Controller` — or one that merely carries
//! mapping annotations, which is how mapped interfaces and inherited bases look. An endpoint's path
//! is written in three places at once: the module's `class.prefix.path`, the class-level
//! `@RequestMapping`, and the method's own mapping. Each is folded against the project first, so
//! `@GetMapping(UserApi.LIST)` is the path the server answers rather than the name source wrote.

use super::{Param, Route, Source, join, normalize, overlap};
use crate::config::{Site, What};
use crate::lang::FileModel;
use crate::lang::common::annotations;
use crate::lang::doc::Doc;
use crate::lang::jvm::{AnnValue, Annotation, Arg, ClassDecl, ClassKind, FnDecl};
use crate::lang::lexer::lex;
use crate::lang::typeexpr::{Ty, TyKind};
use crate::resolve::{Classes, Config, Decl, Folder, TypeRef, module_of, scalar};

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
        let (args, returns, answered) = signature(fold.classes(), cfg, file, &t.fqn, f);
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

/// What the API annotations say about an endpoint, over the words the doc comment carries.
#[derive(Clone, Default)]
struct Told {
    summary: Option<String>,
    description: Option<String>,
    operation_id: Option<String>,
    tags: Vec<String>,
    deprecated: bool,
    /// `@Operation(hidden = true)`, `@Hidden`, `@ApiIgnore`: the endpoint is not part of the API.
    drop: bool,
    /// The status codes the handler declares beside 200, as (`"404"`, "未找到").
    responses: Vec<(String, String)>,
}

impl Told {
    /// What the class says about every endpoint it holds.
    fn on(class: &ClassDecl) -> Self {
        let mut out = Self::default();
        for a in &class.anns {
            match a.simple() {
                "Tag" => push(&mut out.tags, a.str_arg("name")),
                "Api" => {
                    let listed = a.list_arg("tags");
                    if listed.is_empty() {
                        push(&mut out.tags, a.str_arg("value"));
                    } else {
                        out.tags = listed;
                    }
                }
                // A class the source hides serves nothing a document should show.
                "ApiIgnore" => out.drop = true,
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
    fn merge(&mut self, f: &FnDecl) {
        for a in &f.anns {
            self.read(a);
        }
    }

    fn read(&mut self, a: &Annotation) {
        match a.simple() {
            "Operation" => {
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
            "ApiOperation" => {
                self.summary = a.str_arg("value").or_else(|| a.str_arg("summary")).or(self.summary.take());
                self.description = a.str_arg("notes").or(self.description.take());
                self.operation_id = a.str_arg("nickname").or(self.operation_id.take());
                let listed = a.list_arg("tags");
                if !listed.is_empty() {
                    self.tags = listed;
                }
                self.drop |= a.bool_arg("hidden") == Some(true);
            }
            "Hidden" | "ApiIgnore" => self.drop = true,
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
            "ApiResponse" => self.answer(a),
            // `@ApiResponses({@ApiResponse(…), …})`: the answers are written inside.
            "ApiResponses" => {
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

/// What a handler takes and what it gives back: read once per handler, as the conditions are, since
/// none of it depends on which path or verb answered.
fn signature(
    classes: &Classes<'_>,
    cfg: &mut Config,
    file: &FileModel,
    ty: &str,
    f: &FnDecl,
) -> (Vec<Param>, Option<Ty>, Option<String>) {
    let args = f.params.iter().filter_map(|a| param(classes, cfg, file, ty, a, f.doc.as_ref())).collect();
    let told: Option<(Ty, Option<String>)> = f
        .ret
        .clone()
        .map(|ret| (ret, None))
        .or_else(|| inferred(classes, file, ty, f).map(|(ret, at)| (ret, Some(at))));
    (args, told.as_ref().and_then(|(ret, _)| returns(Some(ret))), told.and_then(|(_, at)| at))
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
            .filter(|ret| !ret.is("void") && !ret.is("Unit"))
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

/// One argument: where its value comes from, and what it holds. `None` when the container supplies it,
/// when the project's rules drop it, or when there is nothing to name it by.
fn param(
    classes: &Classes<'_>,
    cfg: &mut Config,
    file: &FileModel,
    ty: &str,
    arg: &Arg,
    doc: Option<&Doc>,
) -> Option<Param> {
    let written = arg.ty.as_ref()?;
    if INJECTED.iter().any(|name| written.is(name)) {
        return None;
    }
    let binding = BINDINGS.iter().find(|(name, _)| arg.has_ann(name));
    let ann = binding.and_then(|(name, _)| arg.ann(name));
    let told = Spoken::of(&arg.anns);
    if told.drop {
        return None;
    }
    let source = match binding {
        Some((_, source)) => *source,
        // No annotation to ask: a value is one request field, an upload is a part, and anything else
        // is an object Spring builds out of the request — a model, not a parameter.
        None if scalar(written.base_simple()) => Source::Query,
        None if written.is("MultipartFile") => Source::Form,
        None if declares_enum(classes, file, ty, written) => Source::Query,
        None => Source::Model,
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
    fn of(anns: &[Annotation]) -> Self {
        let mut out = Self::default();
        for a in anns {
            match a.simple() {
                "Parameter" => {
                    out.name = a.str_arg("name").or_else(|| out.name.take());
                    out.description = a.str_arg("description").or_else(|| out.description.take());
                    out.required = a.bool_arg("required").or(out.required);
                    out.example = a.str_arg("example").or_else(|| out.example.take());
                    out.deprecated |= a.bool_arg("deprecated") == Some(true);
                    out.drop |= a.bool_arg("hidden") == Some(true);
                }
                "ApiParam" => {
                    out.description = a.str_arg("value").or_else(|| out.description.take());
                    out.required = a.bool_arg("required").or(out.required);
                    out.example = a.str_arg("example").or_else(|| out.example.take());
                    out.default = a.str_arg("defaultValue").or_else(|| out.default.take());
                    out.drop |= a.bool_arg("hidden") == Some(true);
                }
                "Hidden" | "ApiIgnore" => out.drop = true,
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

/// What the handler hands back: the body a caller reads, with a transport wrapper stepped through and
/// nothing at all when the method returns no body.
fn returns(ret: Option<&Ty>) -> Option<Ty> {
    let ret = ret?;
    if ret.is("void") || ret.is("Unit") || matches!(ret.kind, TyKind::Function { .. }) {
        return None;
    }
    let inner = match &ret.kind {
        TyKind::Name { args, .. } if args.len() == 1 && WRAPPED.iter().any(|name| ret.is(name)) => {
            Some(args[0].clone())
        }
        _ => None,
    };
    Some(inner.unwrap_or_else(|| ret.clone()))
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
