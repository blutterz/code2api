//! The agent's end: the two tools an AI calls when it finishes a round that touched the contract.
//! `list_endpoints` answers what the project serves, so the checklist it writes names a path the source
//! has instead of one it remembers; `upload_apifox` sends the paths it names, and nothing else.
//!
//! Neither one asks anyone anything. An MCP call arrives from outside the window and the host refuses a
//! dialog in it, so the questions an upload usually asks are read off the project's own answers instead,
//! and a question nobody has answered stops the run with the thing to go and fix — see the headless
//! mode of [`crate::apifox`]. Nothing here invents a destination either: an Apifox project id that was
//! never written down is how an interface lands in somebody else's document.
//!
//! The answers are JSON as text, which is what the host carries back: a model reads the fields, and a
//! person reading the same call sees the same words the upload's balloon says.

use crate::apifox::{self, Outcome};
use crate::mapping::{Cell, Mapping, PATH};
use crate::route::Route;
use crate::state::{Host, Report};
use crate::{Code2Api, view};
use openidea_plugin::{Error, Invocation, McpProvider};
use serde_json::{Value, json};

/// The most paths one upload may name. Past a few hundred the agent is passing the whole project rather
/// than the round it just finished, and the scan plus the import would not fit the minute a task buys.
const MOST: usize = 200;
/// How many rows `list_endpoints` writes out before saying it stopped.
const SHOW: usize = 200;

impl McpProvider for Code2Api {
    fn call(&mut self, tool: &str, arguments: &str, ctx: &Invocation) -> Result<String, Error> {
        let (host, mut report) = Self::report(ctx)?;
        let scope = host.scope().to_string();
        match tool {
            "list_endpoints" => {
                let args = read(tool, arguments, &["filter"])?;
                Ok(listed(&report.routes, &scope, text(&args, "filter")?.as_deref()))
            }
            "upload_apifox" => {
                let args = read(tool, arguments, &["paths"])?;
                self.passed(&host, &mut report, &scope, &args)
            }
            other => Err(Error::Invalid(format!("code2api: unknown tool {other}"))),
        }
    }
}

impl Code2Api {
    /// Sends the `paths` the agent named, and only those. Anything that does not match the source stops
    /// the whole call rather than the one entry: a list the agent has to check line by line after the
    /// fact is a list it will not check.
    fn passed(&mut self, host: &Host, report: &mut Report, scope: &str, args: &Value) -> Result<String, Error> {
        let mut hits: Vec<Route> = Vec::new();
        let mut unmatched: Vec<Value> = Vec::new();
        for entry in paths(args)? {
            let want = asked(&entry);
            let found = over(&report.routes, &want);
            if found.is_empty() {
                unmatched.push(json!({ "given": entry, "near": near(&report.routes, &want) }));
                continue;
            }
            for route in found {
                if !hits.iter().any(|have| same(have, &route)) {
                    hits.push(route);
                }
            }
        }
        if !unmatched.is_empty() {
            return Ok(json!({
                "sent": [],
                "unmatched": unmatched,
                "hint": format!("{} 条路径在源码里没有对上，这一批一条都没发。照 near 里的写法改好再调一次。", unmatched.len()),
            })
            .to_string());
        }
        // Read off the same answers the run would ask, so a module nobody has placed never costs a token
        // on a request that cannot go out.
        let owed = apifox::owed(scope, &hits);
        if !owed.is_empty() {
            return Ok(json!({
                "sent": [],
                "missing": owed,
                "hint": format!("一条都没发：把这些答案先写进 {PATH}，或先在 IDE 里手动传一次。"),
            })
            .to_string());
        }
        let mut rows: Vec<(String, Outcome)> = Vec::new();
        let said = match self.uploaded(host, report, &hits, true, &mut |label, outcome| {
            rows.push((label.to_string(), outcome.clone()));
        }) {
            Ok(said) => said,
            // The batches that answered are worth reading even though the run stopped, and the rows are
            // in the table regardless — so the complaint is carried back as an answer, not an exception.
            Err(error) => {
                return Ok(json!({
                    "stopped": error.to_string(),
                    "batches": rows.iter().map(|(label, outcome)| batch(label, outcome)).collect::<Vec<_>>(),
                    "hint": "这一批没有全部发完：batches 里是已经答过的，前面发成的不会回滚。",
                })
                .to_string());
            }
        };
        let mut total = Outcome::default();
        for (_, outcome) in &rows {
            total.merge(outcome);
        }
        Ok(json!({
            "sent": hits.iter().map(sent).collect::<Vec<_>>(),
            "batches": rows.iter().map(|(label, outcome)| batch(label, outcome)).collect::<Vec<_>>(),
            "totals": counters(&total),
            "said": said,
        })
        .to_string())
    }
}

/// What an upload says it sent: the shape the checklist copies, and nothing an agent has to re-read the
/// source for.
fn sent(route: &Route) -> Value {
    json!({ "method": verb(route), "path": route.path, "module": route.module })
}

fn verb(route: &Route) -> String {
    route.method.clone().unwrap_or_else(|| "ANY".to_string())
}

/// What a call's arguments hold: only the keys the tool takes. A key typed wrong is a call that asked
/// for nothing, and answering 已上传 to that is the one thing a run nobody watches must not do.
fn read(tool: &str, arguments: &str, allowed: &[&str]) -> Result<Value, Error> {
    let Value::Object(map) = serde_json::from_str::<Value>(arguments)
        .map_err(|error| Error::Invalid(format!("code2api: {tool} 的参数读不成 JSON 对象：{error}")))?
    else {
        return Err(Error::Invalid(format!("code2api: {tool} 的参数要写成 JSON 对象")));
    };
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(Error::Invalid(format!(
                "code2api: {tool} 不认得参数 {key}：它只接受 {}",
                allowed.iter().map(|one| format!("`{one}`")).collect::<Vec<_>>().join("、")
            )));
        }
    }
    Ok(Value::Object(map))
}

fn text(args: &Value, key: &str) -> Result<Option<String>, Error> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(one)) => Ok(Some(one.clone())),
        Some(_) => Err(Error::Invalid(format!("code2api: {key} 要写成字符串"))),
    }
}

/// The paths to send, as the agent wrote them: empty strings dropped, everything else kept as it is.
fn paths(args: &Value) -> Result<Vec<String>, Error> {
    let Some(Value::Array(items)) = args.get("paths") else {
        return Err(Error::Invalid(
            "code2api: upload_apifox 要 paths：[\"POST /api/orders\", \"GET /api/orders/{id}\"]".to_string(),
        ));
    };
    let mut out = Vec::new();
    for item in items {
        let Value::String(one) = item else {
            return Err(Error::Invalid("code2api: paths 里每一项都要是一条 \"METHOD /path\"".to_string()));
        };
        if !one.trim().is_empty() {
            out.push(one.trim().to_string());
        }
    }
    if out.is_empty() {
        return Err(Error::Invalid("code2api: paths 是空的：只传这一轮真的改过的接口".to_string()));
    }
    if out.len() > MOST {
        return Err(Error::Invalid(format!("code2api: 一次最多传 {MOST} 条，现在是 {} 条", out.len())));
    }
    Ok(out)
}

/// One entry of that list: the verb it names, if it names one, then the path. A path always starts with
/// `/`, so anything before the first space is the verb — and a cell that wrote two paths in one goes on
/// to the unmatched list instead of being cut in half by guesswork.
fn asked(entry: &str) -> (Option<String>, String) {
    match entry.split_once(char::is_whitespace) {
        Some((verb, path)) if !path.trim().is_empty() => (Some(verb.to_uppercase()), path.trim().to_string()),
        _ => (None, entry.to_string()),
    }
}

/// The routes an entry names. A path written without a verb is every verb that path serves, and a
/// mapping that answers any verb is named by any verb — those two are the source's own width, not a
/// guess at it.
fn over(routes: &[Route], want: &(Option<String>, String)) -> Vec<Route> {
    let (verb, path) = (&want.0, &want.1);
    routes
        .iter()
        .filter(|route| plain(&route.path) == path.as_str())
        .filter(|route| match (verb, &route.method) {
            (None, _) | (Some(_), None) => true,
            (Some(want), Some(served)) => want.eq_ignore_ascii_case(served),
        })
        .cloned()
        .collect()
}

fn same(have: &Route, route: &Route) -> bool {
    (have.file.as_str(), have.line, have.display()) == (route.file.as_str(), route.line, route.display())
}

/// A path as it is compared: a trailing slash carries nothing, and an agent copying one out of prose
/// often drops or adds it.
fn plain(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" => "/",
        cut => cut,
    }
}

/// What the entry was close to, so a path typed wrong is a fix rather than a guess: first the same path
/// under the verbs the source actually serves, then the paths near it.
fn near(routes: &[Route], want: &(Option<String>, String)) -> Vec<String> {
    let path = &want.1;
    let (mut verbs, mut alike) = (Vec::new(), Vec::new());
    for route in routes {
        let said = route.display();
        if plain(&route.path) == path.as_str() {
            say(&mut verbs, &said);
        } else if plain(&route.path).starts_with(path.as_str()) || distance(plain(&route.path), path) <= 2 {
            say(&mut alike, &said);
        }
    }
    alike.sort();
    verbs.extend(alike);
    verbs.truncate(10);
    verbs
}

fn say(list: &mut Vec<String>, said: &str) {
    if !list.iter().any(|have| have == said) {
        list.push(said.to_string());
    }
}

/// How many single edits two paths are apart, said as 4 once past three: a path four edits away is not
/// the one the agent meant to type, and the whole list is not worth sorting for it.
fn distance(one: &str, other: &str) -> usize {
    let (x, y) = (one.chars().collect::<Vec<_>>(), other.chars().collect::<Vec<_>>());
    if x.len().abs_diff(y.len()) > 3 {
        return 4;
    }
    let mut row = (0..=y.len()).collect::<Vec<usize>>();
    for (i, char) in x.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, against) in y.iter().enumerate() {
            let here = (row[j + 1] + 1).min(row[j] + 1).min(diagonal + usize::from(char != against));
            diagonal = row[j + 1];
            row[j + 1] = here;
        }
    }
    row[y.len()]
}

/// The routes as the checklist wants them: counted always, written out only when a filter was given,
/// since copying nine hundred lines to a model answers no question. `missing` goes with both — it is the
/// list of what has to be answered before anything can be sent.
fn listed(routes: &[Route], scope: &str, filter: Option<&str>) -> String {
    let owed = apifox::owed(scope, routes);
    let want = filter.map(str::trim).filter(|one| !one.is_empty()).map(str::to_lowercase);
    let Some(want) = want else {
        return json!({
            "counts": { "total": routes.len() },
            "missing": owed,
            "note": "给了 filter 才列接口：路径、类名、方法名里的任意一段都算。还缺的答案在 missing 里。",
        })
        .to_string();
    };
    let found = routes.iter().filter(|route| says(route).contains(&want)).collect::<Vec<_>>();
    let map = Mapping::load(scope).unwrap_or_default();
    let rows = found.iter().take(SHOW).map(|route| landing(&map, route)).collect::<Vec<_>>();
    json!({
        "endpoints": rows,
        "counts": { "matched": found.len(), "total": routes.len() },
        "truncated": found.len() > rows.len(),
        "missing": owed,
    })
    .to_string()
}

fn says(route: &Route) -> String {
    format!("{} {} {}", route.path, route.class, route.function).to_lowercase()
}

/// One endpoint as the checklist reads it: what to write down, where the handler is if anyone wants to
/// look, and the destination the project's file answers for its module — the words a person reads, not a
/// record that anything was uploaded. A module nothing places has no `target`, and says so in `missing`.
fn landing(map: &Mapping, route: &Route) -> Value {
    let open = Cell::default();
    let (project, folder, models) = match map.row_for(&route.module) {
        Some(row) => (pick(&row.project, &map.project), &row.folder, &row.schema_folder),
        None => (&map.project, &open, &open),
    };
    let mut out = json!({
        "method": verb(route),
        "path": route.path,
        "module": route.module,
        "handler": format!("{}#{}", route.class, route.function),
        "file": route.file,
        "line": route.line + 1,
    });
    // Only a place that is fully named is worth showing: a project with no directory answered is half an
    // answer, and the upload will say so in `missing` rather than land the batch somewhere unnamed.
    if project.filled() && folder.filled() {
        out.as_object_mut().expect("built as an object").insert(
            "target".to_string(),
            json!({
                "project": view::word(project, false),
                "folder": view::word(folder, false),
                "models": view::word(models, false),
            }),
        );
    }
    out
}

/// A module's own answer, else the one written above it: the file's fallback row names no module, and
/// the project-level answer sits over all of them.
fn pick<'a>(own: &'a Cell, fallback: &'a Cell) -> &'a Cell {
    match own.filled() {
        true => own,
        false => fallback,
    }
}

fn batch(label: &str, outcome: &Outcome) -> Value {
    json!({ "label": label, "counts": counters(outcome) })
}

/// What the import answered, in the fields the counters table shows: said per batch, because a run that
/// filed every interface and lost half the models is not a clean one.
fn counters(outcome: &Outcome) -> Value {
    json!({
        "created": outcome.created,
        "updated": outcome.updated,
        "ignored": outcome.ignored,
        "failed": outcome.failed,
        "models_created": outcome.models_created,
        "models_updated": outcome.models_updated,
        "models_ignored": outcome.models_ignored,
        "models_failed": outcome.models_failed,
        "folders_created": outcome.folders_created,
        "folders_failed": outcome.folders_failed,
        "model_folders_created": outcome.model_folders_created,
        "model_folders_failed": outcome.model_folders_failed,
        "errors": outcome.errors,
    })
}
