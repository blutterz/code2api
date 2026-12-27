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
//! Two refusals hold a call to what a person already agreed to. A destination is only yours once someone
//! said yes to that project inside the IDE, and the record of it lives outside the repository, so editing
//! the project's own file cannot point an agent at a new project by itself. And a batch the repository
//! picked rather than a path the caller typed has to have been shown first: the host's confirmation for
//! `upload_apifox` repeats this file's own description rather than the paths about to be sent, so the
//! showing is `list_endpoints`, and the upload only sends what that last handed out.
//!
//! The answers are JSON as text, which is what the host carries back: a model reads the fields, and a
//! person reading the same call sees the same words the upload's balloon says.

use crate::apifox::{self, Outcome};
use crate::changed::{self, Touched};
use crate::mapping::{Mapping, PATH};
use crate::route::Route;
use crate::state::{Host, Report};
use crate::{Code2Api, view};
use openidea_plugin::{Error, Invocation, McpProvider};
use serde_json::{Value, json};

/// The most paths one upload may name. Past a few hundred the agent is passing the whole project rather
/// than the round it just finished, and the scan plus the import would not fit the minute a task buys.
const MOST: usize = 200;
/// The most endpoints a circle may send unattended. Naming paths is the agent's own claim about one
/// round; `changed` is the repository's claim about everything unfinished, which on a branch left open
/// for two days is not a round at all. Past this many, the call has to say which ones it means.
const MOST_CIRCLE: usize = 60;
/// How many rows `list_endpoints` writes out before saying it stopped.
const SHOW: usize = 200;

/// What the project answered for this round: the endpoints its own evidence names, and who said so.
struct Circle {
    touched: Touched,
    picked: Vec<Route>,
    /// Named files holding no interface. A DTO or a service is a normal thing to have edited, so this
    /// is said rather than complained about — but a whole batch of them is a wrong module root.
    silent: Vec<String>,
    /// Names the project does not have at all.
    unknown: Vec<String>,
}

impl Circle {
    /// The answer's own record of what it counted on, so a person reading the call afterwards can tell
    /// a repository's answer from a model's memory — and see that a repository was never asked.
    fn words(&self) -> Value {
        json!({ "endpoints": self.picked.len(), "files": self.touched.words(), "said": self.touched.said() })
    }
}

impl McpProvider for Code2Api {
    fn call(&mut self, tool: &str, arguments: &str, ctx: &Invocation) -> Result<String, Error> {
        let (host, mut report) = Self::report(ctx)?;
        let scope = host.scope().to_string();
        match tool {
            "list_endpoints" => {
                let args = read(tool, arguments, &["filter", "files", "changed"])?;
                self.listed(&host, &report.routes, &scope, &args)
            }
            "upload_apifox" => {
                let args = read(tool, arguments, &["paths", "files", "changed"])?;
                self.passed(&host, &mut report, &scope, &args)
            }
            other => Err(Error::Invalid(format!("code2api: unknown tool {other}"))),
        }
    }
}

/// The selection the project makes instead of the agent's memory. Neither switch given is no circle at
/// all: the call then sends the `paths` it named, which is exactly what it always sent.
fn circle(host: &Host, routes: &[Route], args: &Value) -> Result<Option<Circle>, Error> {
    let repository = flag(args, "changed")?;
    let given = strings(args, "files")?;
    if !repository && given.is_empty() {
        return Ok(None);
    }
    let (touched, unknown) = changed::gather(host, routes, repository, repository, &given);
    let silent = changed::silent(routes, &touched.named());
    Ok(Some(Circle { picked: changed::over(routes, &touched), touched, silent, unknown }))
}

impl Code2Api {
    /// Sends what the round touched: the `paths` the agent named, the endpoints the project's own
    /// evidence names, or the two agree on. Anything that does not match the source stops the whole
    /// call rather than the one entry: a list the agent has to check line by line after the fact is a
    /// list it will not check.
    fn passed(&mut self, host: &Host, report: &mut Report, scope: &str, args: &Value) -> Result<String, Error> {
        let given = paths(args)?;
        let circ = circle(host, &report.routes, args)?;
        if given.is_empty() && circ.is_none() {
            return Err(Error::Invalid(
                "code2api: upload_apifox 要 paths：[\"POST /api/orders\"]，或者用 files/changed 说这一轮动了哪些文件"
                    .to_string(),
            ));
        }
        let mut hits: Vec<Route> = Vec::new();
        let mut unmatched: Vec<Value> = Vec::new();
        for entry in &given {
            let want = asked(entry);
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
        // Where the project decides the batch, its answer wins: paths named as well means both have to
        // agree, which is what keeps a remembered interface out of a round that never touched it.
        let mut from: Option<Value> = None;
        if let Some(circ) = &circ {
            let picked: Vec<Route> = match given.is_empty() {
                true => circ.picked.clone(),
                false => circ.picked.iter().filter(|one| hits.iter().any(|hit| same(hit, one))).cloned().collect(),
            };
            if picked.is_empty() {
                return Ok(json!({
                    "sent": [],
                    "circle": circ.words(),
                    "silent": circ.silent,
                    "unknown": circ.unknown,
                    "hint": match given.is_empty() {
                        true => "一条都没发：这些文件里没有接口，仓库也没说改动落在哪个源文件上。先照 list_endpoints 的 filter 看一圈。",
                        false => "一条都没发：点名的 paths 与这一轮动过的文件没有交集。要么路径来自别的轮次，要么文件写错了。",
                    },
                })
                .to_string());
            }
            if given.is_empty() && picked.len() > MOST_CIRCLE {
                return Ok(json!({
                    "sent": [],
                    "circle": circ.words(),
                    "hint": format!("按仓库改动圈出 {} 条，超过一次能自动传的 {MOST_CIRCLE} 条：这一轮真的改过的请照 paths 点名。", picked.len()),
                })
                .to_string());
            }
            from = Some(circ.words());
            hits = picked;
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
        // What the repository picked rather than what was named, the caller cannot be trusted to have
        // shown anyone: the host's own confirmation for this tool repeats its description instead of the
        // paths, so the batch a person agreed to is the one `list_endpoints` handed out. The same
        // arguments leave the same mark behind, and answers moved since the showing count as a new batch.
        if circ.is_some() {
            let mark = apifox::fingerprint(scope, &hits);
            if self.preview.as_deref() != Some(mark.as_str()) {
                return Ok(json!({
                    "sent": [],
                    "circle": from,
                    "hint": "一条都没发：这一批是仓库圈的，先用人看得懂的样子摊出来。用同样的入参调一次 list_endpoints，把 endpoints 与 missing 给人看过，再调本工具。",
                })
                .to_string());
            }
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
        let who = circ.as_ref().map(|c| &c.touched);
        let mut out = json!({
            "sent": hits.iter().map(|route| sent(route, who)).collect::<Vec<_>>(),
            "batches": rows.iter().map(|(label, outcome)| batch(label, outcome)).collect::<Vec<_>>(),
            "totals": counters(&total),
            "said": said,
        });
        if let Some(words) = from {
            out["circle"] = words;
        }
        Ok(out.to_string())
    }
}

/// What an upload says it sent: the shape the checklist copies, and nothing an agent has to re-read the
/// source for. `why` is said only when the project picked the row, since a path the caller typed itself
/// needs no source quoted back at it.
fn sent(route: &Route, touched: Option<&Touched>) -> Value {
    let mut out = json!({ "method": verb(route), "path": route.path, "module": route.module });
    if let Some(why) = touched.and_then(|t| t.why(&route.file)) {
        out["why"] = Value::String(why.to_string());
    }
    out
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

/// A switch the call wrote. Only `true` asks for anything, and a string where a boolean belongs is
/// complained about rather than read as a no: doing nothing quietly is the failure nobody notices.
fn flag(args: &Value, key: &str) -> Result<bool, Error> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(Error::Invalid(format!("code2api: {key} 要写成 true 或 false，不要引号"))),
    }
}

/// A list of names the call wrote: only `files` is read this way, and one string typed where an array
/// belongs is a mistake to say back rather than a file to guess at.
fn strings(args: &Value, key: &str) -> Result<Vec<String>, Error> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|one| match one {
                Value::String(path) if !path.trim().is_empty() => Ok(path.trim().to_string()),
                Value::String(_) => Ok(String::new()),
                _ => Err(Error::Invalid(format!("code2api: {key} 里每一项都要是一个路径"))),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|list| list.into_iter().filter(|one| !one.is_empty()).collect()),
        Some(_) => Err(Error::Invalid(format!("code2api: {key} 要写成 [\"core/src/main/java/com/shop/O.java\"]"))),
    }
}

/// The paths to send, as the agent wrote them: empty strings dropped, everything else kept as it is.
/// Absent answers with nothing rather than a complaint, since `files` and `changed` are the other way
/// to say what a round was; the call that says neither is the one [`Code2Api::passed`] answers.
fn paths(args: &Value) -> Result<Vec<String>, Error> {
    let given = strings(args, "paths")?;
    if given.len() > MOST {
        return Err(Error::Invalid(format!("code2api: 一次最多传 {MOST} 条，现在是 {} 条", given.len())));
    }
    Ok(given)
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

/// The routes as the checklist wants them: counted always, written out only when a `filter` or a circle
/// was asked for, since copying nine hundred lines to a model answers no question. `missing` goes with
/// both — it is the list of what has to be answered before anything can be sent, read off the batch the
/// call would actually take.
impl Code2Api {
    fn listed(&mut self, host: &Host, routes: &[Route], scope: &str, args: &Value) -> Result<String, Error> {
        let want = text(args, "filter")?.map(|one| one.trim().to_lowercase()).filter(|one| !one.is_empty());
        let circ = circle(host, routes, args)?;
        let picked = circ.as_ref().map_or(routes, |one| one.picked.as_slice());
        let owed = apifox::owed(scope, picked);
        if want.is_none() && circ.is_none() {
            return Ok(json!({
                "counts": { "total": routes.len() },
                "missing": owed,
                "note": "给了 filter 才列接口：路径、类名、方法名里的任意一段都算。给了 changed 或 files 就只列这一轮动过的那些。还缺的答案在 missing 里。",
            })
            .to_string());
        }
        let found = routes
            .iter()
            .filter(|route| want.as_deref().is_none_or(|word| says(route).contains(word)))
            .filter(|route| circ.as_ref().is_none_or(|one| one.picked.iter().any(|have| same(have, route))))
            .cloned()
            .collect::<Vec<Route>>();
        let map = Mapping::load(scope).unwrap_or_default();
        let book = apifox::trust_book(scope);
        let who = circ.as_ref().map(|one| &one.touched);
        let rows = found.iter().take(SHOW).map(|route| landing(&map, route, who, &book)).collect::<Vec<_>>();
        // A round the repository picked is a batch nobody named, so this answer is the showing: what an
        // upload may then send is exactly what was written out here, at this state of the file.
        if circ.is_some() {
            self.preview = Some(apifox::fingerprint(scope, &found));
        }
        let mut out = json!({
            "endpoints": rows,
            "counts": { "matched": found.len(), "total": routes.len() },
            "truncated": found.len() > rows.len(),
            "missing": owed,
        });
        if let Some(one) = &circ {
            out["circle"] = one.words();
            out["silent"] = Value::Array(one.silent.iter().map(|name| Value::String(name.clone())).collect());
            out["unknown"] = Value::Array(one.unknown.iter().map(|name| Value::String(name.clone())).collect());
        }
        Ok(out.to_string())
    }
}

fn says(route: &Route) -> String {
    format!("{} {} {}", route.path, route.class, route.function).to_lowercase()
}

/// One endpoint as the checklist reads it: what to write down, where the handler is if anyone wants to
/// look, and the destination the project's file answers for its module — the words a person reads, not a
/// record that anything was uploaded. A module with no row of its own has no `target` and says so in
/// `missing`: a parent's row places the parent, and the upload still asks the module below it which
/// directory it wants. Only its own project is inherited, which is why a row may bind a subtree to
/// another Apifox project without answering for where inside it the interfaces land. `why` rides along
/// only with a circle, where the project rather than the caller chose the row.
fn landing(map: &Mapping, route: &Route, touched: Option<&Touched>, book: &(String, Vec<(String, String)>)) -> Value {
    let mut out = json!({
        "method": verb(route),
        "path": route.path,
        "module": route.module,
        "handler": format!("{}#{}", route.class, route.function),
        "file": route.file,
        "line": route.line + 1,
    });
    if let Some(why) = touched.and_then(|one| one.why(&route.file)) {
        out["why"] = Value::String(why.to_string());
    }
    let Some(row) = map.own_row(&route.module) else {
        return out;
    };
    let (project, folder, models) = (row.project.or_above(&map.project), &row.folder, &row.schema_folder);
    // Only a place that is fully named is worth showing: a project with no directory answered is half an
    // answer, and the upload will say so in `missing` rather than land the batch somewhere unnamed.
    if project.filled() && folder.filled() {
        out.as_object_mut().expect("built as an object").insert(
            "target".to_string(),
            json!({
                "project": view::word(project, false),
                "folder": view::word(folder, false),
                "models": view::word(models, false),
                // Whether a person on this machine already said yes to writing there. `false` is the one
                // thing an upload from outside will stop on, so it is worth reading before sending.
                "confirmed": apifox::agrees(&book.1, &book.0, &project.value),
            }),
        );
    }
    out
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
