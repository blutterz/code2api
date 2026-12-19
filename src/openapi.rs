//! The document a scan becomes: OpenAPI 3, which is what Apifox imports.
//!
//! Only what the scanner is sure of is written down — the path, the verb, the summary from the doc
//! comment, and the parameters the mapping itself names. Request and response *shapes* belong to the
//! type reader, so they are absent here rather than guessed at.

use crate::route::Route;
use serde_json::{Value, json};

/// What OpenAPI calls the verbs a mapping that names none answers. The format has no "any", and the
/// IDE's own endpoint list reads such a handler as a GET, so the document says the same.
const ANY: &str = "get";

/// The verbs an upload may carry: anything else is a custom mapping this scanner does not claim.
const VERBS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "options"];

/// One document for `routes`, named `title` in Apifox's import log. `under` is the folder the
/// settings name, which every controller becomes a subfolder of; empty means the tree root.
///
/// Returns the document and the routes it left out: a path still holding `${…}` is a placeholder
/// this module's config could not answer, and uploading it would invent an endpoint.
pub fn document(routes: &[Route], title: &str, under: &str) -> (Value, Vec<String>) {
    let mut paths = serde_json::Map::new();
    let mut skipped = Vec::new();
    for route in routes {
        let (Some(path), Some(verb)) = (path(route), verb(route)) else {
            skipped.push(route.display());
            continue;
        };
        let item = paths.entry(path).or_insert_with(|| json!({}));
        item[verb] = operation(route, &verb, under);
    }
    let doc = json!({
        "openapi": "3.0.1",
        "info": { "title": title, "version": "1.0.0", "description": DESCRIPTION },
        "paths": paths,
    });
    (doc, skipped)
}

const DESCRIPTION: &str =
    "由 code2api 从 Spring 控制器源码生成：路径与方法按源码里的写法算出，请求与返回的字段模型尚未包含。";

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
/// itself says about parameters and content types.
fn operation(route: &Route, verb: &str, under: &str) -> Value {
    let controller = simple(&route.class);
    let mut op = json!({
        "tags": [controller.clone()],
        "summary": route.summary.clone().unwrap_or_else(|| route.function.clone()),
        "operationId": format!("{}.{}", controller, route.function),
        "x-apifox-folder": place(under, &controller),
        "responses": { "200": { "description": "成功", "content": content(&route.produces, verb) } },
    });
    let params = parameters(route);
    if !params.is_empty() {
        op["parameters"] = json!(params);
    }
    if !route.consumes.is_empty() {
        op["requestBody"] = json!({ "required": true, "content": content(&route.consumes, verb) });
    }
    op
}

/// Where in Apifox's tree the endpoint lands: one folder per controller, under the folder the
/// settings name. A scan with no folder set files them at the root, as the IDEA plugin does.
fn place(under: &str, controller: &str) -> String {
    if under.is_empty() { controller.to_string() } else { format!("{under}/{controller}") }
}

/// The last segment of a qualified name.
fn simple(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).to_string()
}

/// Path variables plus the `params` and `headers` conditions the mapping declares.
fn parameters(route: &Route) -> Vec<Value> {
    let mut out: Vec<Value> = braces(&route.path)
        .into_iter()
        .map(|name| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } }))
        .collect();
    out.extend(conditions(&route.params, "query"));
    out.extend(conditions(&route.headers, "header"));
    out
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

/// The media types one side speaks. Empty, because the scanner reads no `produces`, means the source
/// never said: `application/json` is what a Spring handler returns by default and what a reader expects.
fn content(types: &[String], verb: &str) -> Value {
    let list: Vec<&str> = match types.is_empty() {
        true if verb == "get" => vec!["application/json"],
        true => vec![],
        false => types.iter().map(String::as_str).collect(),
    };
    list.into_iter().map(|media| (media.to_string(), json!({}))).collect::<Value>()
}
