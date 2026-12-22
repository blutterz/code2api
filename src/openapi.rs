//! The document a scan becomes: OpenAPI 3, which is what Apifox imports.
//!
//! Only what the scanner is sure of is written down — the path, the verb, what the endpoint's own
//! annotations say, the parameters the handler takes, and the shape each of them and the answer have.
//! A shape the model reader could not reach stays a note beside the upload rather than a guess here.

use crate::resolve::{Classes, Config};
use crate::route::{Param, Route, Source};
use crate::schema::{Registry, typed};
use serde_json::{Map, Value, json};

/// What OpenAPI calls the verbs a mapping that names none answers. The format has no "any", and the
/// IDE's own endpoint list reads such a handler as a GET, so the document says the same.
const ANY: &str = "get";

/// The verbs an upload may carry: anything else is a custom mapping this scanner does not claim.
const VERBS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "options"];

/// What a handler that names no content type sends and answers.
const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";
const PARTS: &str = "multipart/form-data";

/// What one upload carries: the document, the endpoints it left out, and what the model reader had to
/// give up on beside the ones it did write.
pub struct Built {
    pub doc: Value,
    /// A path still holding `${…}`, or a verb OpenAPI has no word for. Uploading either would invent.
    pub skipped: Vec<String>,
    /// The types that stayed a name, deduplicated: worth saying rather than quietly writing `{}`.
    pub notes: Vec<String>,
}

/// One document for `routes`, named `title` in Apifox's import log. `under` is the folder the
/// settings name, which every controller becomes a subfolder of; empty means the tree root. Without a
/// class table it carries paths, verbs and parameters, but no field models.
pub fn document(routes: &[Route], title: &str, under: &str) -> (Value, Vec<String>) {
    let built = write(routes, title, under, "", None);
    (built.doc, built.skipped)
}

/// The same document with the models the project's types give: every parameter, body and answer
/// carries its shape, and a shape several of them share is filed once under `components/schemas`.
/// `models_under` is the folder those models go into, beside the one `under` names for the endpoints.
pub fn with_models(
    routes: &[Route],
    title: &str,
    under: &str,
    models_under: &str,
    classes: &Classes<'_>,
    cfg: &mut Config,
) -> Built {
    let mut shapes = Registry::new(classes, cfg);
    write(routes, title, under, models_under, Some(&mut shapes))
}

fn write(
    routes: &[Route],
    title: &str,
    under: &str,
    models_under: &str,
    mut shapes: Option<&mut Registry<'_, '_>>,
) -> Built {
    let models = shapes.is_some();
    let mut paths = Map::new();
    let mut skipped = Vec::new();
    for route in routes {
        let (Some(path), Some(verb)) = (path(route), verb(route)) else {
            skipped.push(route.display());
            continue;
        };
        let item = paths.entry(path).or_insert_with(|| json!({}));
        item[verb] = operation(route, &verb, under, shapes.as_deref_mut());
    }
    let mut doc = json!({
        "openapi": "3.0.1",
        "info": { "title": title, "version": "1.0.0", "description": if models { MODELLED } else { BARE } },
        "paths": paths,
    });
    let (mut notes, mut filed) = match &mut shapes {
        Some(reg) => (std::mem::take(&mut reg.notes), reg.held()),
        None => (Vec::new(), json!({})),
    };
    notes.sort();
    notes.dedup();
    if !filed.as_object().is_some_and(Map::is_empty) {
        // Left alone, the import files a model beside the endpoint that names it. The folder is read
        // from the document even though Apifox only documents `x-apifox-folder` for interfaces: an
        // upload naming a model directory here has that directory built and filled. An empty
        // `models_under` leaves the models beside their interfaces, which is what the root means.
        if !models_under.is_empty()
            && let Some(rows) = filed.as_object_mut()
        {
            for (_name, model) in rows {
                if let Some(object) = model.as_object_mut() {
                    object.insert("x-apifox-folder".to_string(), json!(models_under));
                }
            }
        }
        doc["components"] = json!({ "schemas": filed });
    }
    Built { doc, skipped, notes }
}

const BARE: &str =
    "由 code2api 从 Spring/JAX-RS 源码生成：路径与方法按源码里的写法算出，请求与返回的字段模型尚未包含。";

const MODELLED: &str = "由 code2api 从 Spring/JAX-RS 源码生成：路径与方法按源码里的写法算出，\
                        请求与返回的字段模型按源码里的类型展开，接口注解与注释里的说明一并写入。";

/// The OpenAPI path: braces kept, a regular expression inside one dropped (`{id:\\d+}` is `{id}` to
/// any reader). `None` when a placeholder was never answered.
fn path(route: &Route) -> Option<String> {
    if route.path.contains("${") {
        return None;
    }
    let mut out = String::with_capacity(route.path.len());
    let mut hole = false;
    let mut regex = false;
    for c in route.path.chars() {
        match c {
            '{' => {
                hole = true;
                regex = false;
                out.push(c);
            }
            '}' => {
                hole = false;
                out.push(c);
            }
            ':' | '(' if hole => regex = true,
            _ if hole && regex => {}
            _ if hole && !(c.is_alphanumeric() || c == '_') => {}
            _ => out.push(c),
        }
    }
    Some(out)
}

/// The operation's verb, lowercased; an unnamed mapping becomes [`ANY`]. A verb outside the OpenAPI
/// set (a WebFlux `@RequestMapping(method = CUSTOM)`) has nowhere to go.
fn verb(route: &Route) -> Option<String> {
    let name = route.method.as_deref().unwrap_or("").to_ascii_lowercase();
    match route.method {
        None => Some(ANY.to_string()),
        Some(_) => VERBS.iter().find(|v| **v == name).map(|v| v.to_string()),
    }
}

/// One operation: what the handler is called, where it lands in Apifox's tree, and what the mapping
/// and the handler itself say about its parameters, its body and its answer.
fn operation(route: &Route, verb: &str, under: &str, mut shapes: Option<&mut Registry<'_, '_>>) -> Value {
    let controller = simple(&route.class);
    // A handler grouped by `@Tag` is filed under that name; one that names none goes under its controller.
    let groups: Vec<String> = if route.tags.is_empty() { vec![controller.clone()] } else { route.tags.clone() };
    let mut op = json!({
        "tags": groups.clone(),
        "summary": route.summary.clone().unwrap_or_else(|| route.function.clone()),
        "operationId": route.operation_id.clone().unwrap_or_else(|| format!("{}.{}", controller, route.function)),
        "x-apifox-folder": place(under, &groups[0]),
        "responses": responses(route, verb, shapes.as_deref_mut()),
    });
    if let Some(text) = &route.description {
        op["description"] = json!(text);
    }
    if route.deprecated {
        op["deprecated"] = json!(true);
    }
    let (params, body) = request(route, shapes);
    if !params.is_empty() {
        op["parameters"] = json!(params);
    }
    if let Some(body) = body {
        op["requestBody"] = body;
    } else if !route.consumes.is_empty() {
        // A mapping that names a content type no argument takes: the type is still what the endpoint
        // receives, it just has no fields to list.
        op["requestBody"] = json!({ "required": true, "content": media(&route.consumes, None) });
    }
    op
}

/// Where in Apifox's tree the endpoint lands: one folder per group, under the folder the settings
/// name. A scan with no folder set files them at the root, as the IDEA plugin does.
fn place(under: &str, group: &str) -> String {
    if under.is_empty() { group.to_string() } else { format!("{under}/{group}") }
}

/// Drops the Apifox-only `x-apifox-folder` keys, from every operation and every filed model: the
/// export hands another tool a plain OpenAPI document, with no trace of one product's tree in it.
pub fn strip_apifox(doc: &mut Value) {
    if let Some(items) = doc.get_mut("paths").and_then(Value::as_object_mut) {
        for verb in items.values_mut().filter_map(Value::as_object_mut) {
            for op in verb.values_mut().filter_map(Value::as_object_mut) {
                op.remove("x-apifox-folder");
            }
        }
    }
    let Some(models) = doc.get_mut("components").and_then(Value::as_object_mut) else { return };
    let schemas = models.get_mut("schemas").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut());
    for schema in schemas {
        if let Some(model) = schema.as_object_mut() {
            model.remove("x-apifox-folder");
        }
    }
}

/// The last segment of a qualified name.
fn simple(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).to_string()
}

/// What a request carries: the arguments the handler names, the path variables the mapping declares,
/// the conditions the mapping itself puts on it, and a body when an argument brings one.
fn request(route: &Route, mut shapes: Option<&mut Registry<'_, '_>>) -> (Vec<Value>, Option<Value>) {
    let mut params: Vec<Value> = Vec::new();
    let mut body: Option<Value> = None;
    let mut fields: Map<String, Value> = Map::new();
    let mut needed: Vec<String> = Vec::new();
    let mut parts = false;
    for arg in &route.args {
        match arg.source {
            Source::Body if body.is_none() => {
                let schema = shape_of(arg, route, shapes.as_deref_mut());
                let kinds: Vec<String> =
                    if route.consumes.is_empty() { vec![JSON.to_string()] } else { route.consumes.clone() };
                body = Some(json!({ "required": arg.required, "content": media(&kinds, Some(schema)) }));
            }
            // A handler taking two bodies: the first is what the endpoint reads, the rest have no
            // place in a document that names one.
            Source::Body => {}
            Source::Form => {
                let schema = shape_of(arg, route, shapes.as_deref_mut());
                parts |= schema.get("format").and_then(Value::as_str) == Some("binary");
                if arg.required {
                    needed.push(arg.name.clone());
                }
                fields.insert(arg.name.clone(), schema);
            }
            Source::Model => params.extend(unfolded(arg, route, shapes.as_deref_mut())),
            _ => params.push(parameter(arg, location(arg.source), route, shapes.as_deref_mut())),
        }
    }
    // A path variable the handler does not name as an argument is still one a request has to carry.
    let named: Vec<String> =
        params.iter().filter_map(|p| p.get("name").and_then(Value::as_str)).map(str::to_string).collect();
    params.extend(
        braces(&route.path)
            .into_iter()
            .filter(|name| !named.iter().any(|held| held == name))
            .map(|name| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } })),
    );
    params.extend(conditions(&route.params, "query"));
    params.extend(conditions(&route.headers, "header"));
    if body.is_none() && !fields.is_empty() {
        let kinds: Vec<String> = match (route.consumes.is_empty(), parts) {
            (false, _) => route.consumes.clone(),
            (true, true) => vec![PARTS.to_string()],
            (true, false) => vec![FORM.to_string()],
        };
        let mut schema = json!({ "type": "object", "properties": fields });
        if !needed.is_empty() {
            schema["required"] = json!(needed);
        }
        body = Some(json!({ "required": true, "content": media(&kinds, Some(schema)) }));
    }
    (params, body)
}

/// Where the request carries an argument, in OpenAPI's words. A body, a form field and a model are
/// placed by `request`, which knows they arrive differently.
fn location(source: Source) -> &'static str {
    match source {
        Source::Path => "path",
        Source::Header => "header",
        Source::Cookie => "cookie",
        _ => "query",
    }
}

/// One parameter object: where the value comes from, what it holds, and what the source says about it.
fn parameter(arg: &Param, where_: &str, route: &Route, shapes: Option<&mut Registry<'_, '_>>) -> Value {
    let mut schema = shape_of(arg, route, shapes);
    // A reader looks for the words beside the parameter, where `@Schema` may have left them instead.
    let said =
        arg.description.clone().or_else(|| schema.get("description").and_then(Value::as_str).map(str::to_string));
    if arg.description.is_none() && said.is_some() {
        // Read from the shape and written above it: one copy, in the place a reader looks.
        schema.as_object_mut().map(|one| one.remove("description"));
    }
    let mut out = json!({ "name": arg.name, "in": where_, "required": arg.required, "schema": schema });
    if let Some(text) = said {
        out["description"] = json!(text);
    }
    if let Some(one) = &arg.example {
        out["example"] = typed(one, out.as_object().unwrap().get("schema").unwrap());
    }
    if arg.deprecated {
        out["deprecated"] = json!(true);
    }
    out
}

/// An object bound from the request's fields: its properties as query parameters, which is how a
/// caller sends them. Nothing to list — a `Map`, or a class the project never wrote — leaves the
/// argument itself, carrying the reader's reason as its description.
fn unfolded(arg: &Param, route: &Route, mut shapes: Option<&mut Registry<'_, '_>>) -> Vec<Value> {
    let listed = arg
        .ty
        .as_ref()
        .and_then(|ty| shapes.as_deref_mut().and_then(|reg| reg.fields_of(&route.class, ty)))
        .unwrap_or_default();
    if listed.is_empty() {
        return vec![parameter(arg, "query", route, shapes)];
    }
    listed
        .into_iter()
        .map(|(name, schema, must)| json!({ "name": name, "in": "query", "required": must, "schema": schema }))
        .collect()
}

/// The shape an argument has. A document built without a class table, and an argument whose class has
/// no source, say nothing about the shape rather than naming one.
fn shape_of(arg: &Param, route: &Route, shapes: Option<&mut Registry<'_, '_>>) -> Value {
    shapes.and_then(|reg| reg.parameter(arg, &route.class)).unwrap_or_else(|| json!({}))
}

/// What the handler answers: the code it says, and the shape of what it returns beside it.
fn responses(route: &Route, verb: &str, shapes: Option<&mut Registry<'_, '_>>) -> Value {
    // The answer was written by the handler, unless the source it delegates to said it there.
    let owner = route.returns_in.as_deref().unwrap_or(&route.class);
    let said = route.returns.as_ref().and_then(|ty| shapes.and_then(|reg| reg.shape_of_written(owner, ty)));
    let mut out = Map::new();
    out.insert("200".to_string(), json!({ "description": "成功", "content": answered(&route.produces, verb, said) }));
    for (code, text) in &route.responses {
        match out.get_mut(code.as_str()) {
            Some(one) => one["description"] = json!(text),
            None => {
                out.insert(code.clone(), json!({ "description": text }));
            }
        }
    }
    Value::Object(out)
}

/// The media types one side speaks, each carrying the shape when the reader reached one.
fn media(types: &[String], schema: Option<Value>) -> Value {
    types
        .iter()
        .map(|kind| {
            let held = match &schema {
                Some(one) => json!({ "schema": one.clone() }),
                None => json!({}),
            };
            (kind.clone(), held)
        })
        .collect()
}

/// What an endpoint answers with: the types the mapping names, or `application/json` once a model
/// was read for it — which is what a REST handler returns whatever the verb. A handler that returns
/// nothing and names no type claims no answer.
fn answered(types: &[String], verb: &str, schema: Option<Value>) -> Value {
    match (types.is_empty(), schema.is_some()) {
        (true, false) if verb != ANY => media(&[], None),
        (true, _) => media(&[JSON.to_string()], schema),
        _ => media(types, schema),
    }
}

/// A Spring condition becomes a parameter: `force=true` is a query parameter with a default, a bare
/// `force` is one without.
fn conditions(items: &[String], location: &str) -> Vec<Value> {
    items
        .iter()
        .filter_map(|item| {
            let (name, value) = match item.split_once('=') {
                Some((n, v)) => (n.trim(), Some(v.trim())),
                None => (item.trim(), None),
            };
            (!name.is_empty() && name.chars().all(|c| !c.is_whitespace())).then(|| {
                let mut schema = json!({ "type": "string" });
                if let Some(v) = value {
                    schema["default"] = json!(v);
                }
                json!({ "name": name, "in": location, "required": value.is_none(), "schema": schema })
            })
        })
        .collect()
}

/// The names inside the path's braces, in order, without their regular expressions.
fn braces(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        let inner = &rest[open + 1..open + close];
        let name = inner.split([':', '(']).next().unwrap_or(inner);
        if !name.is_empty() && !out.iter().any(|n: &String| n == name) {
            out.push(name.to_string());
        }
        rest = &rest[open + close + 1..];
    }
    out
}
