//! The upload: what the settings say, what the user is asked, what is sent, and what Apifox answered.
//!
//! The token never passes through here. The request carries the literal `{{secret:apifox_token}}`
//! and the host substitutes it on the way out, so no path in this plugin can print or store it.

use crate::openapi::Built;
use crate::resolve::module_of;
use crate::route::Route;
use openidea_plugin::{Error, HttpRequest, HttpResponse, PickItem, host};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Where Apifox's open API lives, unless the settings name another one.
const SAAS: &str = "https://api.apifox.com";
/// The open API version every request declares. Apifox answers `422 Invalid Parameter` for a value
/// it does not serve, and the version it documents as supported is this one.
const API_VERSION: &str = "2024-03-28";
/// The secret the user enters under Settings › Plugins.
const TOKEN: &str = "apifox_token";
/// How long the import may take before the request gives up: a large document is parsed server-side.
const TIMEOUT: u32 = 55_000;
/// How long a token check may take. It answers two small reads, so it should never be the slow part.
const QUICK: u32 = 15_000;
/// The settings page the upload reads, and the one an error points at.
const PAGE: &str = "upload";

/// What the import answered, in the words the balloon uses. Endpoints and data models are counted
/// apart: a run that filed every interface and lost half the models is not a clean one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    created: u32,
    updated: u32,
    ignored: u32,
    failed: u32,
    models_created: u32,
    models_updated: u32,
    models_ignored: u32,
    models_failed: u32,
    /// The directories Apifox made or refused: the difference between a batch that landed where the
    /// picker said and one that landed flat in the root. Said when it is not zero, so an import that
    /// quietly ignored the folder an upload asked for is visible in the summary.
    folders_created: u32,
    folders_failed: u32,
    model_folders_created: u32,
    model_folders_failed: u32,
    errors: Vec<String>,
}

impl Outcome {
    /// One line, honest about partial failure: a run where anything failed never reads as a success.
    /// Every count is named, so a run that changed nothing says so instead of reading as one.
    pub fn line(&self) -> String {
        if self.changed() == 0 && self.errors.is_empty() {
            return "Apifox 里的接口和数据模型没有变化：已与本次上传一致".to_string();
        }
        let mut out = format!("接口 新增 {}、更新 {}、跳过 {}", self.created, self.updated, self.ignored,);
        if self.models_created + self.models_updated + self.models_ignored > 0 || self.models_failed > 0 {
            out.push_str(&format!(
                "；数据模型 新增 {}、更新 {}、跳过 {}",
                self.models_created, self.models_updated, self.models_ignored,
            ));
        }
        let folders = self.folders_created + self.model_folders_created;
        if folders > 0 {
            out.push_str(&format!("；新建目录 {folders} 个"));
        }
        if self.failed > 0 {
            out.push_str(&format!("；{} 个接口失败", self.failed));
        }
        if self.models_failed > 0 {
            out.push_str(&format!("；{} 个数据模型失败", self.models_failed));
        }
        if self.folders_failed + self.model_folders_failed > 0 {
            out.push_str(&format!("；{} 个目录失败", self.folders_failed + self.model_folders_failed));
        }
        if let Some(first) = self.errors.first() {
            out.push_str(&format!("：{first}"));
            if self.errors.len() > 1 {
                out.push_str(&format!("（还有 {} 条）", self.errors.len() - 1));
            }
        }
        out
    }

    /// Whether the import touched anything at all.
    fn changed(&self) -> u32 {
        self.created
            + self.updated
            + self.ignored
            + self.failed
            + self.models_failed
            + self.folders_created
            + self.model_folders_created
    }

    /// Whether the line may be read as a success.
    fn ok(&self) -> bool {
        self.failed == 0
            && self.models_failed == 0
            && self.folders_failed == 0
            && self.model_folders_failed == 0
            && self.errors.is_empty()
    }

    /// Adds what a second import of the same upload answered: the batches of a multi-module run
    /// report one summary, and an error anywhere in them says so about the whole run.
    fn merge(&mut self, other: &Outcome) {
        self.created += other.created;
        self.updated += other.updated;
        self.ignored += other.ignored;
        self.failed += other.failed;
        self.models_created += other.models_created;
        self.models_updated += other.models_updated;
        self.models_ignored += other.models_ignored;
        self.models_failed += other.models_failed;
        self.folders_created += other.folders_created;
        self.folders_failed += other.folders_failed;
        self.model_folders_created += other.model_folders_created;
        self.model_folders_failed += other.model_folders_failed;
        self.errors.extend(other.errors.iter().cloned());
    }

    /// The counters of one import answer, or the reason the answer cannot be read. `scope` is the
    /// opened project, whose remembered project id is dropped when it cannot be written to.
    fn read(response: &HttpResponse, scope: &str) -> Result<Self, Error> {
        let text = response.text();
        if !matches!(response.status, 200..=299) {
            let said = refused(response);
            let mut hint = String::new();
            // The API version gate is the failure that outlives a release: say what to change.
            if said.contains("版本号") && said.contains("失效") {
                hint.push_str("（Apifox 的开放 API 版本号变了，插件需要跟上）");
            }
            // A project this token cannot write to is not worth keeping: remembered, it would make
            // every later upload fail the same way.
            if refused_project(response.status, &said) && forget_project(scope) {
                hint.push_str("（本项目记住的项目 ID 已清除，下次上传会重新选）");
            }
            return Err(Error::Failed(format!("Apifox 返回 {}：{said}{hint}", response.status)));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Failed(format!("Apifox 的返回不是 JSON：{}", clip(&text))))?;
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        let outcome = Self::from(&data);
        if data.get("counters").is_none() && outcome.errors.is_empty() {
            return Err(Error::Failed(format!("Apifox 没有给出导入结果：{}", clip(&text))));
        }
        Ok(outcome)
    }

    /// The counters and the errors of one answer. A partial failure arrives as a plain 200 with
    /// `errors`, which is why nothing here is trusted until both have been read.
    fn from(data: &Value) -> Self {
        let counters = data.get("counters").cloned().unwrap_or(Value::Null);
        let number = |key: &str| counters.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
        let errors = data
            .get("errors")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let message = item.get("message").and_then(Value::as_str)?;
                        match item.get("code").and_then(Value::as_u64) {
                            Some(code) => Some(format!("{message}（{code}）")),
                            None => Some(message.to_string()),
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Outcome {
            created: number("endpointCreated"),
            updated: number("endpointUpdated"),
            ignored: number("endpointIgnored"),
            failed: number("endpointFailed"),
            models_created: number("schemaCreated"),
            models_updated: number("schemaUpdated"),
            models_ignored: number("schemaIgnored"),
            models_failed: number("schemaFailed"),
            folders_created: number("endpointFolderCreated"),
            folders_failed: number("endpointFolderFailed"),
            model_folders_created: number("schemaFolderCreated"),
            model_folders_failed: number("schemaFolderFailed"),
            errors,
        }
    }
}

/// One module mapping's share of an upload: where its endpoints go, how many, and the document built
/// for them. `label` is what the confirm and the summary call this batch.
struct Batch {
    target: Target,
    label: String,
    routes: usize,
    built: Built,
}

/// Which part of the upload a line speaks for: the modules it carried and the project they reached.
/// Batches can share a project and differ only by folder, so both are said.
fn batch_label(scope: &str, target: &Target, modules: &BTreeSet<&str>) -> String {
    let named = match modules.len() {
        1 => modules.iter().next().copied().filter(|m| !m.is_empty()).unwrap_or("（根模块）").to_string(),
        n => format!("{n} 个模块"),
    };
    let place = &target.place;
    let mut out = format!("{named} → {}", project_label(scope, &place.project));
    if !place.named.endpoint.is_empty() {
        out.push_str(&format!("，目录「{}」", place.said(Which::Endpoint)));
    }
    out
}

/// Uploads `routes` as one import per Apifox target, asking the questions the settings left open, and
/// answers the line to show when it finished. `build` turns the routes and the folder into the
/// document: the caller owns the parsed project, this module only sends what it is handed.
/// `scope` is the opened project's root, which is what a remembered answer belongs to.
pub fn upload(
    scope: &str,
    routes: &[Route],
    title: &str,
    build: &mut dyn FnMut(&[Route], &str) -> Built,
) -> Result<String, Error> {
    if routes.is_empty() {
        return Ok("这个范围内没有扫描到接口。".to_string());
    }
    ensure_token()?;
    let settings = Settings::read();
    settings.usable()?;
    let task = host::begin_task("上传接口到 Apifox", true);
    let Some(answers) = settings.answers(scope)? else {
        return Ok("已取消上传。".to_string());
    };
    if let Some(said) = settings.unmapped(scope, routes, &answers)? {
        return Ok(said);
    }
    // One document per target: the data models a batch names travel with it, so a module that
    // belongs to another Apifox project never files this one's types in it either.
    let Some((groups, unreadable)) = settings.groups(scope, routes, &answers)? else {
        return Ok("已取消上传。".to_string());
    };
    let batches: Vec<Batch> = groups
        .into_iter()
        .map(|(target, list)| {
            let modules = list.iter().map(|r| r.module.as_str()).collect::<BTreeSet<_>>();
            let built = build(&list, &target.place.folder);
            Batch { label: batch_label(scope, &target, &modules), routes: list.len(), target, built }
        })
        .collect();
    let steps = 3 + batches.len() as u32;
    task.report(2, Some(steps), Some("生成 OpenAPI 文档"));
    let skipped: usize = batches.iter().map(|b| b.built.skipped.len()).sum();
    let notes: usize = batches.iter().map(|b| b.built.notes.len()).sum();
    if task.is_cancelled() || !settings.confirm(title, &batches, skipped, unreadable)? {
        return Ok("已取消上传。".to_string());
    }
    let total = batches.len();
    let mut done = Outcome::default();
    let mut lines: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for (index, batch) in batches.iter().enumerate() {
        if total > 1 {
            task.report(3 + index as u32, Some(steps), Some(&format!("导入第 {} / {} 批", index + 1, total)));
        }
        let outcome = match settings.import_once(&batch.built.doc, &batch.target, scope) {
            Ok(outcome) => outcome,
            // The host drops an in-flight request once the task's cancel button is pressed.
            Err(Error::Cancelled) => return Ok("已取消上传。".to_string()),
            Err(error) => {
                let which = if total > 1 {
                    format!("第 {} 批（{}）", index + 1, batch.label)
                } else {
                    "本次上传".to_string()
                };
                let before = if index > 0 {
                    format!("前面 {} 批已导入：{}\n", index, done.line())
                } else {
                    String::new()
                };
                return Err(Error::Failed(format!("{before}{which}没有导入成功：{error}")));
            }
        };
        done.merge(&outcome);
        let said = if total > 1 { format!("{}：{}", batch.label, outcome.line()) } else { String::new() };
        if outcome.ok() {
            lines.push(said);
        } else {
            failures.push(said);
        }
    }
    task.report(steps, Some(steps), Some("完成"));
    let partial = !failures.is_empty();
    let mut line = if total > 1 { [lines, failures].concat().join("\n") } else { done.line() };
    if skipped > 0 {
        line.push_str(&format!("；{skipped} 个路径含未解析的占位符，未上传"));
    }
    if notes > 0 {
        line.push_str(&format!("；{notes} 个类型没能完全展开"));
    }
    if !partial && done.ok() {
        Ok(line)
    } else {
        Err(Error::Failed(format!("部分接口没有导入成功：{line}")))
    }
}

/// Stops before anything is built when the token is not there to send. A capability the user never
/// granted reads exactly like an empty token, and the plugin cannot tell the two apart; the page
/// this opens holds both the field and the switches.
fn ensure_token() -> Result<(), Error> {
    if host::secret_is_set(TOKEN) {
        return Ok(());
    }
    let _ = host::open_permissions();
    Err(Error::Invalid(format!(
        "还没有拿到 Apifox 访问令牌：在刚打开的 code2api 插件页里填写 {TOKEN}，并允许使用钥匙串"
    )))
}

/// Checks the token the way the command means: is it accepted, and can this project's
/// Apifox project be reached with it? Two small reads, and nothing is written either way.
pub fn check(scope: &str) -> Result<String, Error> {
    ensure_token()?;
    let settings = Settings::read();
    settings.usable()?;
    let me = settings.get("/api/v1/current-user", None)?;
    let named = ["name", "nickname"]
        .iter()
        .filter_map(|key| me.get("data").and_then(Value::as_object)?.get(*key)?.as_str())
        .find(|name| !name.trim().is_empty());
    let mut line = match named {
        Some(name) => format!("令牌有效：{}。", name.trim()),
        None => "令牌有效：Apifox 认这个令牌。".to_string(),
    };
    // The chosen project lives in the plugin's own store, which the settings page cannot show, so
    // this command is also where the answer for this project is visible.
    match remembered(&project_key(scope)) {
        Some(id) if looks_like_id(&id) => {
            settings.get(&format!("/api/v1/projects/{id}/settings"), Some(&id))?;
            let name = settings
                .list_projects()
                .ok()
                .and_then(|rows| rows.into_iter().find(|row| row.id == id).and_then(|row| row.name));
            line.push_str(&match name {
                Some(name) => format!("本项目上传到「{name}」({id})，可以访问。"),
                None => format!("项目 {} 也可以访问。", project_label(scope, &id)),
            });
        }
        _ => line.push_str("本项目还没有选择 Apifox 项目：用「code2api: 选择上传到哪个 Apifox 项目」，或上传时选。"),
    }
    Ok(line)
}

/// Temporary: does Apifox answer the lists an upload picks from, and does this plugin read the
/// answer correctly? Read-only; the report goes to a notification on this machine.
pub fn probe(scope: &str) -> Result<String, Error> {
    ensure_token()?;
    let settings = Settings::read();
    settings.usable()?;
    let Some(project) = remembered(&project_key(scope)).filter(|id| looks_like_id(id)) else {
        return Err(Error::Invalid("本项目还没有选择 Apifox 项目".to_string()));
    };
    let folders = |list: Vec<Folder>| {
        let shown = list.iter().take(4).map(|f| format!("{}#{}", f.path, f.id)).collect::<Vec<_>>().join(" ");
        format!("{} 条：{shown}", list.len())
    };
    let names = |list: Vec<Named>| {
        let shown = list.iter().take(4).map(|n| format!("{}#{}", n.name, n.id)).collect::<Vec<_>>().join(" ");
        format!("{} 条：{shown}", list.len())
    };
    // Where the interfaces of the last import actually sit: the tree of folders and endpoints.
    let tree = settings.get(&format!("/api/v1/projects/{project}/api-tree-list"), Some(&project))?;
    let rows = tree.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(format!(
        "项目 {project}\n接口目录 {}\n数据模型目录 {}\n模块 {}\n分支 {}\n树 {}",
        folders(settings.endpoint_folders(&project)?),
        folders(settings.schema_folders(&project)?),
        names(settings.apifox_modules(&project)?),
        names(settings.branches(&project)?),
        counted(&rows, 0),
    ))
}

/// The tree, said as `目录(接口数)`, so a folder the import never made is visible at a glance.
fn counted(rows: &[Value], depth: u8) -> String {
    let mut out = Vec::new();
    for row in rows {
        let kind = row.get("type").and_then(Value::as_str).unwrap_or("?");
        let name = row.get("name").and_then(Value::as_str).unwrap_or("?");
        let kids = row.get("children").and_then(Value::as_array).cloned().unwrap_or_default();
        if kind == "apiDetail" || kind == "endpoint" {
            continue;
        }
        let apis = kids
            .iter()
            .filter(|k| matches!(k.get("type").and_then(Value::as_str), Some("apiDetail") | Some("endpoint")))
            .count();
        out.push(format!(
            "{name}({apis}接口/{}子){}",
            kids.len(),
            if depth < 2 && !kids.is_empty() { format!(" {}", counted(&kids, depth + 1)) } else { String::new() }
        ));
        if out.len() >= 6 {
            break;
        }
    }
    if out.is_empty() { "（没有目录）".to_string() } else { out.join(" ") }
}
/// command again offers what was chosen before, so it is also how you see the answer.
pub fn choose_project(scope: &str) -> Result<String, Error> {
    ensure_token()?;
    let settings = Settings::read();
    settings.usable()?;
    let before = remembered(&project_key(scope));
    let chosen = settings.pick_project(scope, before.as_deref())?;
    Ok(match chosen {
        Some(id) => format!("本项目的接口上传到 Apifox 项目 {}。", project_label(scope, &id)),
        None => match before {
            Some(id) => format!("未更改，本项目仍上传到 Apifox 项目 {}。", project_label(scope, &id)),
            None => "没有选择项目：上传时会再问。".to_string(),
        },
    })
}

/// What the settings page says. Nothing is required: a server left at 公网 SaaS is the public one, an
/// empty import mode leaves that question in the upload, and an empty module table sends every
/// controller to the one project and folder the answers name — which is all a first run needs.
#[derive(Clone, Debug, Default)]
struct Settings {
    base: String,
    /// The address written for a private deployment when it is not one that can be used. Such a
    /// setting stops an upload: sending the token to the public site instead would file this
    /// project's interfaces in an Apifox the user never chose.
    unusable: Option<String>,
    /// The folder an upload starts from (接口导入到), until a module row names another one.
    folder: String,
    mode: Option<Decision>,
    /// 匹配到相同数据模型时. Its own question: a team often keeps the fields it added to a model by
    /// hand while letting the source rewrite the interfaces around it.
    schema_mode: Option<Decision>,
    /// 接口位置改变时: whether an endpoint whose path moved follows it into its new directory.
    moved: Option<bool>,
    /// 「代码模块与 Apifox 项目的对应关系」, in the order the page lists its rows.
    rows: Vec<ModuleRow>,
}

/// One row of that table. An empty cell follows the setting above it, so a row only has to say what
/// makes this module different. The IDs are what the import API takes: `moduleId`, a schema folder,
/// a branch — Apifox has no way to name those in the document itself.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ModuleRow {
    /// Switched off: the module follows the rows above it instead of this one.
    #[serde(default = "every_row")]
    enabled: bool,
    /// The code module (`eairp-api`, `common/common-all`) or a controller's `@module` name. Empty:
    /// the row speaks for every module the table does not name.
    module: String,
    /// Apifox 项目 ID.
    project: String,
    /// Apifox 模块 ID.
    apifox_module: String,
    /// 接口导入到: the folder path the controllers hang under.
    folder: String,
    /// 数据模型导入到: the schema folder's ID.
    schema_folder: String,
    /// 分支/版本: the branch ID; empty is the main branch.
    branch: String,
}

/// A row written before the 启用 column existed is a row the user added: it counts.
fn every_row() -> bool {
    true
}

impl ModuleRow {
    /// Whether this row speaks for a module: its own name, or a module above it in the tree, so
    /// `common` covers `common/common-all`. An empty name is the table's fallback row.
    fn covers(&self, module: &str) -> bool {
        self.module.is_empty() || self.module == module || module.starts_with(&format!("{}/", self.module))
    }
}

impl Settings {
    fn read() -> Self {
        let url = trimmed("baseUrl");
        let private = host::setting_string("server").as_deref() == Some("private");
        let (base, unusable) = match (private, server_of(&url)) {
            (true, Some(base)) => (base, None),
            (true, None) => (SAAS.to_string(), Some(url.clone())),
            (false, _) => (SAAS.to_string(), None),
        };
        Self {
            base,
            unusable,
            folder: trimmed("folder").trim_matches('/').to_string(),
            mode: Decision::from_id(&trimmed("overwrite")),
            schema_mode: Decision::from_id(&trimmed("schemaOverwrite")),
            moved: match trimmed("moved").as_str() {
                "MOVE" => Some(true),
                "ASK" => None,
                // Not asking is the setting's own default, and what an older page without the
                // field means: an endpoint that changed path stays where it is in Apifox.
                _ => Some(false),
            },
            rows: read_rows(),
        }
    }

    /// Stops before a question is asked when the server the settings name cannot be reached.
    fn usable(&self) -> Result<(), Error> {
        let Some(url) = &self.unusable else {
            return Ok(());
        };
        let _ = host::open_settings(Some(PAGE));
        if url.is_empty() {
            return Err(Error::Invalid(
                "「私有化部署」的服务器地址还没填：填成 https://apifox.example.com".to_string(),
            ));
        }
        Err(Error::Invalid(format!(
            "「私有化部署」的服务器地址 {url:?} 不是一个 https 地址：填成 https://apifox.example.com"
        )))
    }

    /// The row that answers for a module: the most specific one that covers it.
    fn row_for(&self, module: &str) -> Option<&ModuleRow> {
        self.rows.iter().filter(|row| row.enabled && row.covers(module)).max_by_key(|row| row.module.chars().count())
    }

    /// Routes grouped by where they go, in the order they first appear: one import per distinct
    /// target, so a project with three mapped modules files three documents rather than one mixed.
    /// The second half of the answer says whether a target list could not be read. `Ok(None)` is a
    /// question the user dismissed, which stops the upload.
    fn groups(
        &self,
        scope: &str,
        routes: &[Route],
        answers: &Answers,
    ) -> Result<Option<(Vec<Group>, bool)>, Error> {
        let mut lists = Lists::new(self, &answers.project);
        let mut saved = placements(scope);
        let mut groups: Vec<Group> = Vec::new();
        let mut settled: BTreeSet<String> = BTreeSet::new();
        for route in routes {
            let target =
                match groups.iter().find(|(_, list)| list.first().is_some_and(|seen| seen.module == route.module)) {
                    // A module already placed travels as one batch: the questions are asked per module.
                    Some((target, _)) => Target::of(target.place.clone(), answers),
                    None => {
                        let mut place = self.pinned(&route.module, &saved, answers, &mut lists);
                        // A module this project already answered for goes where it was answered, even when
                        // the answer was the root: re-reading the lists to ask the same question again
                        // would be the cost of an upload that changed nothing.
                        let known = saved.get(&route.module).is_some_and(|place| place.project == answers.project);
                        if !known && !place.placed() {
                            place = match lists.asked.clone() {
                                Some(asked) => asked,
                                None => match lists.pick(&route.module, &place)? {
                                    Some(picked) => picked,
                                    None => return Ok(None),
                                },
                            };
                            lists.asked = Some(place.clone());
                        }
                        if saved.get(&route.module) != Some(&place) {
                            settled.insert(route.module.clone());
                            saved.insert(route.module.clone(), place.clone());
                        }
                        Target::of(place, answers)
                    }
                };
            match groups.iter_mut().find(|(seen, _)| *seen == target) {
                Some((_, list)) => list.push(route.clone()),
                None => groups.push((target, vec![route.clone()])),
            }
        }
        if !settled.is_empty() {
            remember_placements(scope, &saved);
        }
        Ok(Some((groups, lists.partial)))
    }

    /// What the settings pin for a module, over what this project answered for it the last time it was
    /// uploaded. A row's cells may be ids or names: a name is read against Apifox's lists, so the table
    /// can be written in words and still send the numbers the import wants.
    fn pinned(
        &self,
        module: &str,
        saved: &BTreeMap<String, Placement>,
        answers: &Answers,
        lists: &mut Lists,
    ) -> Placement {
        let mut place = saved.get(module).filter(|place| place.project == answers.project).cloned().unwrap_or_default();
        place.project = answers.project.clone();
        let row = self.row_for(module);
        let number = |cell: &str| looks_like_id(cell.trim()).then(|| cell.trim().parse::<u64>().ok()).flatten();
        if let Some(id) = row.and_then(|row| number(&row.project)) {
            place.project = id.to_string();
        }
        // 「接口导入到」 is the table's fallback: a row that names a folder wins over it, and it wins
        // over the question — a person who wrote a directory meant that one.
        let folder = row
            .map(|row| row.folder.trim().to_string())
            .filter(|cell| !cell.is_empty())
            .unwrap_or_else(|| self.folder.clone());
        if !folder.is_empty() {
            let folder = folder.trim_matches('/');
            match lists.resolve(folder, Which::Endpoint) {
                Some((id, named)) => {
                    place.endpoint = Some(id);
                    place.named.endpoint = named;
                    // The id says where the batch goes; the document needs no path beside it, and one
                    // would be read as a directory under it.
                    place.folder = String::new();
                }
                // A name the tree does not have is a directory this upload means to make, not a
                // mistake to stop on: the document names it and the import files the controllers under
                // it, from the project's root.
                None => {
                    place.endpoint = None;
                    place.folder = folder.to_string();
                    place.named.endpoint = folder.to_string();
                }
            }
        }
        if let Some(row) = row {
            for (cell, which) in
                [(&row.schema_folder, Which::Schema), (&row.apifox_module, Which::Module), (&row.branch, Which::Branch)]
            {
                let Some((id, named)) = lists.resolve(cell, which) else { continue };
                match which {
                    Which::Schema => place.schema = Some(id),
                    Which::Module => place.module = Some(id),
                    Which::Branch => place.branch = Some(id),
                    Which::Endpoint => place.endpoint = Some(id),
                }
                place.named.set(which, named);
            }
        }
        place
    }

    /// A module the source named with `@module` that the table has no row for is not a decision this
    /// plugin can make: its interfaces would land in the default project, which is what the tag was
    /// written to avoid. `Some(text)` stops the upload with the answer to show instead. The plugin
    /// cannot write settings, so adding the row is the user's to do.
    fn unmapped(&self, scope: &str, routes: &[Route], answers: &Answers) -> Result<Option<String>, Error> {
        if self.rows.is_empty() {
            return Ok(None);
        }
        let loose: Vec<&str> = routes
            .iter()
            .filter(|r| r.module != module_of(&r.file) && self.row_for(&r.module).is_none())
            .map(|r| r.module.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if loose.is_empty() {
            return Ok(None);
        }
        let named = loose.iter().map(|m| format!("「{m}」")).collect::<Vec<_>>().join("、");
        let items = [
            PickItem::new("default", "本次和其它接口一起上传")
                .description(&format!("进入 {}；已存在的对应关系不变", project_label(scope, &answers.project))),
            PickItem::new("settings", "打开设置页加对应关系")
                .description("在「代码模块与 Apifox 项目的对应关系」里各加一行，本次上传停下"),
        ];
        Ok(match host::pick(&format!("{named}还没有对应的 Apifox 模块"), &items)?.as_deref() {
            Some("settings") => {
                let _ = host::open_settings(Some(PAGE));
                Some(format!("已打开 Code2Api 设置页：为 {named} 补上对应关系，然后重新上传。"))
            }
            None => Some("已取消上传。".to_string()),
            _ => None,
        })
    }

    /// What this upload does: which Apifox project by default, and how what already exists is
    /// treated. `Ok(None)` is a dismissed question.
    fn answers(&self, scope: &str) -> Result<Option<Answers>, Error> {
        let Some(project) = self.project(scope)? else {
            return Ok(None);
        };
        let Some(decision) = self.decision(scope)? else {
            return Ok(None);
        };
        let Some(schema_decision) = self.schema_decision(scope)? else {
            return Ok(None);
        };
        let Some(moved) = self.moved(scope)? else {
            return Ok(None);
        };
        Ok(Some(Answers { project, decision, schema_decision, moved }))
    }

    /// The go-ahead, saying what each batch is about to do: a run that sends six documents should
    /// say so before the first one is on its way — and say where each batch lands, since that is the
    /// part a person can check against their own Apifox project.
    fn confirm(&self, title: &str, batches: &[Batch], skipped: usize, unreadable: bool) -> Result<bool, Error> {
        let Some(first) = batches.first() else {
            return Ok(false);
        };
        let count: usize = batches.iter().map(|b| b.routes).sum();
        let mut asked = format!("把 {title} 的 {count} 个接口上传到 Apifox？");
        for batch in batches {
            let place = &batch.target.place;
            let mut where_ =
                format!("接口目录 {}、数据模型 {}", place.said(Which::Endpoint), place.said(Which::Schema));
            if place.module.is_some() && !place.named.module.is_empty() {
                where_.push_str(&format!("、模块 {}", place.said(Which::Module)));
            }
            if place.branch.is_some() {
                where_.push_str(&format!("、分支 {}", place.said(Which::Branch)));
            }
            asked.push_str(&format!("\n· {}：{} 个接口 → {where_}", batch.label, batch.routes));
        }
        asked.push_str("\n每个控制器在所选目录下各建一层。");
        if unreadable {
            asked.push_str("\nApifox 的目录列表没读到：上面的目录按设置页写的算。");
        }
        let first = &first.target;
        asked.push_str(&format!(
            "\n已存在的接口：{}；数据模型：{}；接口位置改变时{}。",
            decision_words(first.decision),
            decision_words(first.schema_decision),
            if first.move_folder { "移动到对应目录" } else { "不移动" },
        ));
        asked.push_str("\n未匹配到的接口和数据模型不会被删除。");
        if skipped > 0 {
            asked.push_str(&format!("\n{skipped} 个路径含未解析的占位符，这次不会上传。"));
        }
        host::confirm("上传到 Apifox", &asked)
    }

    /// Which project to import into: the one chosen for this project before, else picked from
    /// Apifox's list and remembered.
    fn project(&self, scope: &str) -> Result<Option<String>, Error> {
        if let Some(saved) = remembered(&project_key(scope)).filter(|id| looks_like_id(id)) {
            return Ok(Some(saved));
        }
        self.pick_project(scope, None)
    }

    /// The list of projects this token reaches, in a quick pick you can type into. Chosen ids are
    /// remembered for `scope` only; `current` is what this project answered last time, said in the
    /// title. A list that cannot be read leaves the id to type, since an upload should not stop
    /// because one small call failed — except when it failed on a permission, which no typed id can
    /// work around. `Ok(None)` is a dismissed question, which stops the upload.
    fn pick_project(&self, scope: &str, current: Option<&str>) -> Result<Option<String>, Error> {
        let listed = match self.list_projects() {
            Ok(rows) => rows,
            Err(error) if refused_permission(&error) => return Err(error),
            Err(_) => Vec::new(),
        };
        if listed.is_empty() {
            return self.type_project_id(scope, current);
        }
        let title = match current {
            Some(id) => format!("上传到哪个 Apifox 项目（当前 {id}）"),
            None => "上传到哪个 Apifox 项目".to_string(),
        };
        let items: Vec<PickItem> = listed.iter().map(Project::item).collect();
        let Some(chosen) = host::pick(&title, &items)? else {
            return Ok(None);
        };
        remember(&project_key(scope), &chosen);
        // The list is the only place the name is read from; keeping it says which project an
        // upload is about, where a bare id would not.
        match listed.iter().find(|row| row.id == chosen).and_then(|row| row.name.as_deref()) {
            Some(name) if !name.trim().is_empty() => remember(&name_key(scope), name.trim()),
            _ => {
                forget(&name_key(scope));
            }
        }
        Ok(Some(chosen))
    }

    /// The fallback: type an id, as before the list existed. Says why it is asking.
    fn type_project_id(&self, scope: &str, current: Option<&str>) -> Result<Option<String>, Error> {
        let mut title = "Apifox 项目 ID（在网页版的项目设置里可以看到）".to_string();
        title.push_str(&match current {
            Some(id) => format!("，当前是 {id}，回车沿用"),
            None => "，选一次之后记住".to_string(),
        });
        let Some(answer) = host::input(&title, current)? else {
            return Ok(None);
        };
        let answer = answer.trim().to_string();
        if !looks_like_id(&answer) {
            return Err(Error::Invalid(format!("{answer:?} 不是项目 ID：项目 ID 只有数字")));
        }
        let changed = remembered(&project_key(scope)).as_deref() != Some(answer.as_str());
        remember(&project_key(scope), &answer);
        if changed {
            // A typed id says nothing about its name; an old one would name the wrong project.
            forget(&name_key(scope));
        }
        Ok(Some(answer))
    }

    /// How an endpoint that already exists is treated: the mode the settings name, else the
    /// remembered choice, else asked once and remembered after.
    fn decision(&self, scope: &str) -> Result<Option<Decision>, Error> {
        self.ask_decision("已存在的接口如何处理", self.mode, &decision_key(scope), Decision::detail)
    }

    /// The same for a data model that already exists. Asked apart because a model is where someone
    /// who cannot edit the source adds a field or an example, and losing those to an overwrite is the
    /// complaint a merge does answer.
    fn schema_decision(&self, scope: &str) -> Result<Option<Decision>, Error> {
        self.ask_decision("已存在的数据模型如何处理", self.schema_mode, &schema_key(scope), Decision::model_detail)
    }

    /// One "what happens to what is already there" question, from the setting, then the remembered
    /// answer, then the pick that gets remembered.
    fn ask_decision(
        &self,
        title: &str,
        mode: Option<Decision>,
        key: &str,
        detail: fn(Decision) -> &'static str,
    ) -> Result<Option<Decision>, Error> {
        if let Some(mode) = mode {
            return Ok(Some(mode));
        }
        if let Some(id) = remembered(key)
            && let Some(chosen) = Decision::from_id(&id)
        {
            return Ok(Some(chosen));
        }
        let items: Vec<PickItem> = Decision::ALL
            .iter()
            .map(|kind| PickItem::new(kind.id(), kind.label()).description(detail(*kind)))
            .collect();
        let Some(chosen) = host::pick(title, &items)? else {
            return Ok(None);
        };
        let Some(chosen) = Decision::from_id(&chosen) else {
            return Ok(None);
        };
        remember(key, chosen.id());
        Ok(Some(chosen))
    }

    /// 接口位置改变时: whether an endpoint whose path moved follows it into its new directory. The
    /// answer the settings leave open is asked once and remembered, as the others are.
    fn moved(&self, scope: &str) -> Result<Option<bool>, Error> {
        if let Some(moved) = self.moved {
            return Ok(Some(moved));
        }
        if let Some(answer) = remembered(&moved_key(scope)) {
            return Ok(Some(answer == "MOVE"));
        }
        let items = [
            PickItem::new("KEEP", "不移动").description("接口换了路径也不动它在 Apifox 里的位置"),
            PickItem::new("MOVE", "移动到对应目录").description("随本次导入把它挪到源码里写的那个目录"),
        ];
        let Some(chosen) = host::pick("接口位置改变时", &items)? else {
            return Ok(None);
        };
        remember(&moved_key(scope), &chosen);
        Ok(Some(chosen == "MOVE"))
    }

    /// One batch's import, and what Apifox answered for it.
    fn import_once(&self, doc: &Value, target: &Target, scope: &str) -> Result<Outcome, Error> {
        match host::fetch(&self.import_request(doc, target)) {
            Ok(response) => Outcome::read(&response, scope),
            // The network capability is optional: show where to allow it rather than a bare denial.
            Err(Error::Denied(_)) => {
                let _ = host::open_permissions();
                Err(Error::Failed(format!("没有访问 {} 的权限：在刚打开的权限页里允许后重试", host_of(&self.base))))
            }
            Err(error) => Err(error),
        }
    }

    /// The import call. `input` is the document as a JSON string, which is how the API takes one
    /// inline. Only the ids a target actually carries are sent: an empty `moduleId` means the
    /// project's default module, and naming one the user never chose would file the batch elsewhere.
    fn import_request(&self, doc: &Value, target: &Target) -> HttpRequest {
        let mut options = json!({
            "endpointOverwriteBehavior": target.decision.id(),
            "schemaOverwriteBehavior": target.schema_decision.id(),
            "updateFolderOfChangedEndpoint": target.move_folder,
            "prependBasePath": false,
            // Hard-coded: a scan that missed a controller must never delete the interfaces it missed.
            "deleteUnmatchedResources": false,
        });
        let mut send = |key: &str, value: Option<u64>| {
            if let Some(value) = value {
                options.as_object_mut()?.insert(key.to_string(), json!(value));
            }
            Some(())
        };
        let place = &target.place;
        send("targetEndpointFolderId", place.endpoint);
        send("targetSchemaFolderId", place.schema);
        send("moduleId", place.module);
        send("targetBranchId", place.branch);
        let body = json!({ "input": doc.to_string(), "options": options });
        let url = format!("{}/v1/projects/{}/import-openapi?locale=zh-CN", self.base, place.project);
        let mut request =
            self.signed(HttpRequest::post(&url, body.to_string()).header("Content-Type", "application/json"));
        request.timeout_ms = Some(TIMEOUT);
        request
    }

    /// One GET against the same server, answered with Apifox's own words when it refuses.
    /// `project` is the id a project-scoped call names in its `X-Project-Id` header.
    fn get(&self, path: &str, project: Option<&str>) -> Result<Value, Error> {
        let mut request = self.signed(HttpRequest::get(&format!("{}{path}", self.base)));
        if let Some(project) = project {
            request = request.header("X-Project-Id", project);
        }
        request.timeout_ms = Some(QUICK);
        let response = host::fetch(&request).map_err(|error| match error {
            Error::Denied(_) => {
                let _ = host::open_permissions();
                Error::Failed(format!("没有访问 {} 的权限：在刚打开的权限页里允许后重试", host_of(&self.base)))
            }
            other => other,
        })?;
        if !matches!(response.status, 200..=299) {
            return Err(Error::Failed(format!("Apifox 返回 {}：{}", response.status, refused(&response))));
        }
        serde_json::from_str(&response.text())
            .map_err(|_| Error::Failed(format!("Apifox 的返回不是 JSON：{}", clip(&response.text()))))
    }

    /// The projects this token reaches. Not project-scoped, so no `X-Project-Id`.
    fn list_projects(&self) -> Result<Vec<Project>, Error> {
        let value = self.get("/api/v1/user-projects", None)?;
        Ok(value
            .get("data")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        let id = match row.get("id")? {
                            Value::String(id) => id.clone(),
                            Value::Number(id) => id.to_string(),
                            _ => return None,
                        };
                        let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
                        Some(Project {
                            id,
                            name: text("name").filter(|name| !name.trim().is_empty()),
                            team: row
                                .get("team")
                                .and_then(|t| t.get("name"))
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// 接口目录: the project's endpoint folder tree, flattened to paths the user recognises.
    fn endpoint_folders(&self, project: &str) -> Result<Vec<Folder>, Error> {
        let value = self.get("/api/v1/api-detail-folders", Some(project))?;
        Ok(flat(&value))
    }

    /// 数据模型目录: the same shape, asked with the project in the query.
    fn schema_folders(&self, project: &str) -> Result<Vec<Folder>, Error> {
        let value = self.get(&format!("/api/v1/api-schema-folders?projectId={project}"), Some(project))?;
        Ok(flat(&value))
    }

    /// The project's 模块 (the old 分组). One of them is what the import's `moduleId` names.
    fn apifox_modules(&self, project: &str) -> Result<Vec<Named>, Error> {
        let value = self.get(&format!("/api/v1/projects/{project}/modules"), Some(project))?;
        Ok(named(&value))
    }

    /// The project's branches, `main` included: what `targetBranchId` names.
    fn branches(&self, project: &str) -> Result<Vec<Named>, Error> {
        let value = self.get(&format!("/api/v1/projects/{project}/sprint-branches"), Some(project))?;
        Ok(named(&value))
    }

    /// Headers every call to Apifox carries, including the placeholder the host fills with the
    /// token. This is the only place the `Authorization` header is built.
    fn signed(&self, request: HttpRequest) -> HttpRequest {
        request
            .header("Accept", "application/json")
            .header("X-Apifox-Api-Version", API_VERSION)
            .header("Authorization", &format!("Bearer {{{{secret:{TOKEN}}}}}"))
    }
}

/// Where one code module's interfaces go, in the ids Apifox answers its lists with. Remembered per
/// module, so the second upload of a module needs no question. Nothing here is typed: 接口目录,
/// 数据模型目录, 模块 and 分支 are numbers to the import and the lists are the one place those numbers
/// have names beside them — which is why the settings table's cells may say a name instead.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Placement {
    /// The Apifox project's id: what the import is posted to.
    project: String,
    /// 接口导入到 (`x-apifox-folder`): the folder the controllers become subfolders of. Empty when
    /// `endpoint` names a folder that already exists: the id places the batch, so the document needs
    /// no path of its own.
    folder: String,
    /// 接口目录: `targetEndpointFolderId`. `None` is the project's root.
    endpoint: Option<u64>,
    /// 数据模型导入到: `targetSchemaFolderId`. A model has no folder name in the document, so an id is
    /// the only way one goes anywhere.
    schema: Option<u64>,
    /// The Apifox 模块 the batch belongs to: `moduleId`. `None` is the project's default module.
    module: Option<u64>,
    /// 分支: `targetBranchId`. `None` is the main branch.
    branch: Option<u64>,
    /// The four ids above as Apifox's tree calls them. A confirm that reads `#6492412` is a confirm
    /// nobody can check against their own project.
    named: Names,
}

/// The names of a placement, said next to the confirm and the summary.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Names {
    endpoint: String,
    schema: String,
    module: String,
    branch: String,
}

impl Names {
    fn set(&mut self, which: Which, named: String) {
        match which {
            Which::Endpoint => self.endpoint = named,
            Which::Schema => self.schema = named,
            Which::Module => self.module = named,
            Which::Branch => self.branch = named,
        }
    }
}

impl Placement {
    /// Whether anything at all says where the interfaces go: a folder by id or by name. `false` is the
    /// upload asking, since a batch that answers nothing lands flat in the project's root.
    fn placed(&self) -> bool {
        self.endpoint.is_some() || !self.folder.is_empty()
    }

    /// Says where one kind of thing goes, in words: the name the list gave it, or what the absence of
    /// an id means.
    fn said(&self, which: Which) -> String {
        let (named, none) = match which {
            Which::Endpoint => (&self.named.endpoint, "项目根目录"),
            Which::Schema => (&self.named.schema, "数据模型根目录"),
            Which::Module => (&self.named.module, "默认模块"),
            Which::Branch => (&self.named.branch, "主分支"),
        };
        let named = if named.is_empty() { none } else { named.as_str() };
        match self.id_of(which) {
            Some(id) => format!("{named}（#{id}）"),
            None => named.to_string(),
        }
    }

    fn id_of(&self, which: Which) -> Option<u64> {
        match which {
            Which::Endpoint => self.endpoint,
            Which::Schema => self.schema,
            Which::Module => self.module,
            Which::Branch => self.branch,
        }
    }
}

/// The four things a placement names a place for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Endpoint,
    Schema,
    Module,
    Branch,
}

/// One batch's placement, plus how what already exists in Apifox is treated. Equal targets mean one
/// import: what groups the routes is this, not the module name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    place: Placement,
    decision: Decision,
    schema_decision: Decision,
    move_folder: bool,
}

/// One batch of the upload: the routes that share a destination, and that destination.
type Group = (Target, Vec<Route>);

impl Target {
    fn of(place: Placement, answers: &Answers) -> Self {
        Target {
            place,
            decision: answers.decision,
            schema_decision: answers.schema_decision,
            move_folder: answers.moved,
        }
    }
}

/// The answers of a folder question: the id to file under, what Apifox calls it, and the path the
/// document's controllers hang from beneath it. An empty path means the controllers' own names, and an
/// id of `None` is the project's root.
type Picked = (Option<u64>, String, String);

/// The lists an upload picks from, read once per project: three modules asking the same project four
/// times each would be twelve requests for the same four answers. A list that cannot be read is an
/// empty one — the question is skipped and the go-ahead says what that leaves, instead of stopping an
/// upload that needs nothing from it.
struct Lists<'a> {
    settings: &'a Settings,
    project: String,
    modules: Option<Vec<Named>>,
    endpoints: Option<Vec<Folder>>,
    schemas: Option<Vec<Folder>>,
    branches: Option<Vec<Named>>,
    /// Where this upload put the first module nobody had placed: a project with one destination
    /// usually has one, so the next batch does not ask the same four questions again.
    asked: Option<Placement>,
    /// Whether a list had to be skipped because its call failed.
    partial: bool,
}

/// The quick pick's two answers that are not folders of the tree.
const ROOT: &str = "root";
const FRESH: &str = "new";

impl<'a> Lists<'a> {
    fn new(settings: &'a Settings, project: &str) -> Self {
        Lists {
            settings,
            project: project.to_string(),
            modules: None,
            endpoints: None,
            schemas: None,
            branches: None,
            asked: None,
            partial: false,
        }
    }

    fn tried_modules(&mut self) -> Vec<Named> {
        if self.modules.is_none() {
            match self.settings.apifox_modules(&self.project) {
                Ok(rows) => self.modules = Some(rows),
                Err(_) => self.partial = true,
            }
        }
        self.modules.clone().unwrap_or_default()
    }

    fn tried_endpoints(&mut self) -> Vec<Folder> {
        if self.endpoints.is_none() {
            match self.settings.endpoint_folders(&self.project) {
                Ok(rows) => self.endpoints = Some(rows),
                Err(_) => self.partial = true,
            }
        }
        self.endpoints.clone().unwrap_or_default()
    }

    fn tried_schemas(&mut self) -> Vec<Folder> {
        if self.schemas.is_none() {
            match self.settings.schema_folders(&self.project) {
                Ok(rows) => self.schemas = Some(rows),
                Err(_) => self.partial = true,
            }
        }
        self.schemas.clone().unwrap_or_default()
    }

    fn tried_branches(&mut self) -> Vec<Named> {
        if self.branches.is_none() {
            match self.settings.branches(&self.project) {
                Ok(rows) => self.branches = Some(rows),
                Err(_) => self.partial = true,
            }
        }
        self.branches.clone().unwrap_or_default()
    }

    /// A settings cell that names one of the lists: by its id, or by the name the list shows beside
    /// it. An id no list carries still places the batch — a row written against another project's tree
    /// is the user's to pin, not ours to doubt.
    fn resolve(&mut self, cell: &str, which: Which) -> Option<(u64, String)> {
        let cell = cell.trim();
        if cell.is_empty() {
            return None;
        }
        let want = looks_like_id(cell).then(|| cell.parse::<u64>().ok()).flatten();
        let found = match which {
            Which::Endpoint => self
                .tried_endpoints()
                .into_iter()
                .find(|folder| want.is_some_and(|id| folder.id == id) || matches(&folder.path, cell))
                .map(|folder| (folder.id, folder.path)),
            Which::Schema => self
                .tried_schemas()
                .into_iter()
                .find(|folder| want.is_some_and(|id| folder.id == id) || matches(&folder.path, cell))
                .map(|folder| (folder.id, folder.path)),
            Which::Module => self
                .tried_modules()
                .into_iter()
                .find(|row| want.is_some_and(|id| row.id == id) || row.name == cell)
                .map(|row| (row.id, row.name)),
            Which::Branch => self
                .tried_branches()
                .into_iter()
                .find(|row| want.is_some_and(|id| row.id == id) || row.name == cell)
                .map(|row| (row.id, row.name)),
        };
        found.or(want.map(|id| (id, String::new())))
    }

    /// Where a module nobody has placed goes: its 模块, its 接口目录, its 数据模型目录 and its 分支,
    /// each out of Apifox's own lists. A list with one row answers itself; a list with none leaves the
    /// project's root, which the go-ahead says out loud. `Ok(None)` is a dismissed question.
    fn pick(&mut self, module: &str, from: &Placement) -> Result<Option<Placement>, Error> {
        let mut place = from.clone();
        place.project = self.project.clone();
        let modules = self.tried_modules();
        let asked = format!("「{module}」传到");
        if modules.len() > 1 {
            let items = modules.iter().map(Named::item).collect::<Vec<_>>();
            let Some(chosen) = host::pick(&format!("{asked}哪个 Apifox 模块"), &items)? else { return Ok(None) };
            let (id, name) = chosen.parse::<u64>().ok().map(|id| (id, name_of(&modules, id))).unwrap_or_default();
            place.module = Some(id);
            place.named.module = name;
        } else if let Some(one) = modules.first() {
            // One module is the project's default one: the import already puts the batch there, and
            // naming it would pin the answer for a project that gains a module tomorrow.
            place.named.module = one.name.clone();
        }
        let endpoints = self.tried_endpoints();
        let (id, named, under) = match self.pick_folder(&format!("{asked}哪个接口目录"), &endpoints, true)? {
            Some(picked) => picked,
            None => return Ok(None),
        };
        place.endpoint = id;
        place.named.endpoint = named;
        place.folder = under;
        let schemas = self.tried_schemas();
        if schemas.is_empty() {
            place.schema = None;
        } else if schemas.len() == 1 {
            place.schema = schemas.first().map(|folder| folder.id);
            place.named.schema = schemas.first().map(|folder| folder.path.clone()).unwrap_or_default();
        } else {
            let (id, named, _) = match self.pick_folder("数据模型传到哪个目录", &schemas, false)? {
                Some(picked) => picked,
                None => return Ok(None),
            };
            place.schema = id;
            place.named.schema = named;
        }
        let branches = self.tried_branches();
        if branches.len() > 1 {
            let mut items = vec![PickItem::new(ROOT, "主分支").description("接口进项目的正式分支")];
            items.extend(branches.iter().map(Named::item));
            let Some(chosen) = host::pick(&format!("{asked}哪个分支"), &items)? else { return Ok(None) };
            if chosen != ROOT {
                let (id, name) = chosen.parse::<u64>().ok().map(|id| (id, name_of(&branches, id))).unwrap_or_default();
                place.branch = Some(id);
                place.named.branch = name;
            }
        } else if let Some(one) = branches.first().filter(|one| one.name != "main") {
            place.branch = Some(one.id);
            place.named.branch = one.name.clone();
        }
        Ok(Some(place))
    }

    /// A directory question: the tree in a pick, with the project's root among it and — where a new
    /// directory is the answer people usually want — a new one above it. `Ok(None)` is dismissed.
    fn pick_folder(&self, title: &str, rows: &[Folder], fresh: bool) -> Result<Option<Picked>, Error> {
        // Nothing to choose from says the tree could not be read, or the project has no folders yet.
        // Either way the root is the only answer, and a question with one answer is noise: the
        // go-ahead says where the batch lands instead.
        if rows.is_empty() {
            return Ok(Some((None, String::new(), String::new())));
        }
        let mut items: Vec<PickItem> = Vec::new();
        if fresh {
            items.push(
                PickItem::new(FRESH, "新建一层目录").description("控制器各建一层，新目录建在下一个问题选定的目录下"),
            );
        }
        items.push(PickItem::new(ROOT, "（项目根目录）").description("不再分目录，接口和模型直接落在根下"));
        items.extend(rows.iter().map(Folder::item));
        let Some(chosen) = host::pick(title, &items)? else { return Ok(None) };
        if chosen == ROOT {
            return Ok(Some((None, String::new(), String::new())));
        }
        if chosen == FRESH {
            let Some(name) = host::input("新目录叫什么（控制器名各建在它下面一层）", None)? else {
                return Ok(None);
            };
            let name = name.trim().trim_matches('/').to_string();
            if name.is_empty() {
                return Err(Error::Invalid("新建目录要有名字：填了名字才会建在 Apifox 里".to_string()));
            }
            let mut parents = vec![PickItem::new(ROOT, "建在项目根下")];
            parents.extend(rows.iter().map(Folder::item));
            let Some(parent) = host::pick(&format!("「{name}」建在哪个目录下"), &parents)? else {
                return Ok(None);
            };
            let found = (parent != ROOT).then(|| rows.iter().find(|folder| folder.id.to_string() == parent)).flatten();
            let named = match found {
                Some(folder) => format!("{}/{name}", folder.path),
                None => name.clone(),
            };
            return Ok(Some((found.map(|folder| folder.id), named, name)));
        }
        Ok(rows
            .iter()
            .find(|folder| folder.id.to_string() == chosen)
            .map(|folder| (Some(folder.id), folder.path.clone(), String::new())))
    }
}

/// A list row's name by its id, which is all a quick pick answers back with.
fn name_of(rows: &[Named], id: u64) -> String {
    rows.iter().find(|row| row.id == id).map(|row| row.name.clone()).unwrap_or_default()
}

/// Whether a table cell names a folder of the tree: the whole path, or the part of it under the
/// module's root, so `后端/erp` finds `根目录/后端/erp`.
fn matches(path: &str, cell: &str) -> bool {
    let cell = cell.trim_matches('/');
    path == cell || path.ends_with(&format!("/{cell}")) || path.split_once('/').is_some_and(|(_, rest)| rest == cell)
}

/// The answers an upload asks for once, which the module rows then refine per batch.
#[derive(Clone, Debug)]
struct Answers {
    project: String,
    decision: Decision,
    schema_decision: Decision,
    moved: bool,
}

/// What the settings' module table says, as the plugin reads it: rows that are switched on and name
/// something. A table the IDE cannot answer for (no `storage`-style read, an older page) is no table:
/// every module then follows the single target the rest of the settings describe, as before.
fn read_rows() -> Vec<ModuleRow> {
    host::setting("modules")
        .and_then(|raw| serde_json::from_str::<Vec<ModuleRow>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row.enabled)
        .collect()
}

/// How an import mode is said inside a sentence about what already exists.
fn decision_words(decision: Decision) -> &'static str {
    match decision {
        Decision::Overwrite => "会覆盖所有字段",
        Decision::Merge => "将智能合并",
        Decision::Keep => "不导入，保持原样",
        Decision::Duplicate => "保留两者，重复的另建一份",
    }
}

/// One Apifox project, as the list names it.
struct Project {
    id: String,
    name: Option<String>,
    team: Option<String>,
}

/// One folder of an Apifox tree — 接口目录 or 数据模型目录 — with the path the user reads in the
/// picker and the id the import takes. A name alone is no use to the import: two folders in
/// different branches can be called the same thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: u64,
    pub path: String,
}

/// A 模块 or a 分支: an id with the name beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub id: u64,
    pub name: String,
}

impl Named {
    fn item(&self) -> PickItem {
        PickItem::new(&self.id.to_string(), &self.name)
    }
}

impl Folder {
    fn item(&self) -> PickItem {
        PickItem::new(&self.id.to_string(), &self.path)
    }
}

/// The folder tree Apifox answers with, walked into `父/子` paths. A project carries one root per
/// 模块 and they are all named 根目录, so the root stays in the path: folding it away would list two
/// different `后端` folders identically.
pub fn flat(value: &Value) -> Vec<Folder> {
    let mut out = Vec::new();
    walk(value.get("data").and_then(Value::as_array), "", &mut out, 0);
    out
}

fn walk(nodes: Option<&Vec<Value>>, prefix: &str, out: &mut Vec<Folder>, depth: u8) {
    let Some(nodes) = nodes else { return };
    for node in nodes {
        let Some(id) = node.get("id").and_then(id_of) else { continue };
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("（未命名）");
        let path = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        out.push(Folder { id, path: path.clone() });
        // A hand-made tree deep enough to loop is not worth a stack overflow over.
        if depth < 16 {
            walk(node.get("children").and_then(Value::as_array), &path, out, depth + 1);
        }
    }
}

/// What Apifox calls a thing that has an id, in the two spellings its responses mix.
fn id_of(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The flat `data` list of the module and branch endpoints.
pub fn named(value: &Value) -> Vec<Named> {
    value
        .get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let name = row.get("name").and_then(Value::as_str)?.trim();
                    Some(Named { id: row.get("id").and_then(id_of)?, name: name.to_string() })
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Project {
    /// The row in the quick pick. The id is in the label so typing it filters by it too, and it is
    /// what stays visible once a project's name is one of several the same.
    fn item(&self) -> PickItem {
        let label = match &self.name {
            Some(name) => format!("{name} ({})", self.id),
            None => self.id.clone(),
        };
        match &self.team {
            Some(team) if !team.trim().is_empty() => {
                PickItem::new(&self.id, &label).description(&format!("团队 {team}"))
            }
            _ => PickItem::new(&self.id, &label),
        }
    }
}

/// Answers remembered before the project id left the settings page; `forget` clears these too.
const LEGACY_PROJECT_KEY: &str = "apifox.project";
const LEGACY_DECISION_KEY: &str = "apifox.overwrite";

/// A remembered answer belongs to one opened project: `storage` is shared by every project, and a
/// project id that carries over is an interface filed in the wrong place.
fn project_key(scope: &str) -> String {
    namespaced("project", scope)
}

fn decision_key(scope: &str) -> String {
    namespaced("overwrite", scope)
}

/// Where a model that already exists goes: asked apart from the interfaces, so remembered apart.
fn schema_key(scope: &str) -> String {
    namespaced("schema-overwrite", scope)
}

/// 接口位置改变时, once per project.
fn moved_key(scope: &str) -> String {
    namespaced("endpoint-moved", scope)
}

/// The name of the project remembered under `project_key`, from the list it was picked out of.
fn name_key(scope: &str) -> String {
    namespaced("project-name", scope)
}

/// Where each code module of this project goes, as one key holding them all: 清除记住的答案 then
/// drops the whole table at once, and a module list is not something `storage` can prefix-search.
fn placement_key(scope: &str) -> String {
    namespaced("targets", scope)
}

/// The placements this project answered for, by code module. A store that cannot be read, or an
/// answer written by another version, is worth what an empty one is: the upload asks.
fn placements(scope: &str) -> BTreeMap<String, Placement> {
    remembered(&placement_key(scope)).and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
}

/// Writes the whole table in one go: an upload that placed four modules answers with one write, and a
/// value that cannot be serialised leaves the old answers rather than half of them.
fn remember_placements(scope: &str, all: &BTreeMap<String, Placement>) {
    if let Ok(raw) = serde_json::to_string(all) {
        remember(&placement_key(scope), &raw);
    }
}

/// A project id as it should be said to a person: with its name when this project picked that very
/// id from Apifox's list, alone when the id was typed, remembered from another question, or named by
/// a module row — a name belongs to one project, and saying it for another would be a lie.
fn project_label(scope: &str, id: &str) -> String {
    match (remembered(&project_key(scope)).as_deref(), remembered(&name_key(scope))) {
        (Some(chosen), Some(name)) if chosen == id => format!("「{name}」({id})"),
        _ => id.to_string(),
    }
}

/// Keys are capped at 256 bytes, so a deep path gives up its front — which says least about which
/// project a root is.
fn namespaced(name: &str, scope: &str) -> String {
    let mut out = format!("{name}@{}", scope.trim_start_matches('/'));
    while out.len() > 250 {
        let Some(cut) = out.find('/') else { break };
        out = format!("{name}@{}", &out[cut + 1..]);
    }
    out
}

/// A setting as written, without the space around it.
fn trimmed(key: &str) -> String {
    host::setting_string(key).unwrap_or_default().trim().to_string()
}

/// The host of a URL, which is what a permission is about.
fn host_of(url: &str) -> String {
    url.split_once("://").map(|(_, rest)| rest.trim_end_matches('/').to_string()).unwrap_or_else(|| url.to_string())
}

/// The server an address names: https, with something that reads as a host after it. The token
/// rides on every request, so plain http and half-typed addresses are not servers.
fn server_of(url: &str) -> Option<String> {
    let host = url.strip_prefix("https://")?.split(['/', '?']).next()?;
    (host.contains('.') && !host.chars().any(char::is_whitespace)).then(|| url.trim_end_matches('/').to_string())
}

/// Apifox's own reason for a refusal. It answers a refused call with `{"errorMessage": …}`, but a
/// validation failure arrives as `message` or `detail` — at the top level or under `data` — and
/// then `details` usually names what it rejected.
fn refused(response: &HttpResponse) -> String {
    let text = response.text();
    let Ok(said) = serde_json::from_str::<Value>(&text) else {
        return clip(&text);
    };
    let word = ["errorMessage", "message", "detail"]
        .iter()
        .find_map(|key| [Some(&said), said.get("data")].into_iter().flatten().find_map(|v| v.get(*key)?.as_str()));
    let mut line = word.map(str::to_string).unwrap_or_else(|| clip(&text));
    if let Some(fields) = complained(&said) {
        line.push_str(&format!("（{fields}）"));
    }
    line
}

/// The messages Apifox lists under `details`, when it lists any.
fn complained(value: &Value) -> Option<String> {
    let list = [Some(value), value.get("data")].into_iter().flatten().find_map(|v| v.get("details")?.as_array())?;
    let named: Vec<String> = list
        .iter()
        .filter_map(|item| item.as_str().or_else(|| item.get("message").and_then(Value::as_str)).map(str::to_string))
        .collect();
    (!named.is_empty()).then(|| named.join("；"))
}

/// Drops what this project remembers about which Apifox to import into, answering whether there was
/// anything to drop. Its name goes with its id: kept alone, it would name another project.
fn forget_project(scope: &str) -> bool {
    let mut dropped = false;
    for key in [project_key(scope), name_key(scope), LEGACY_PROJECT_KEY.to_string()] {
        dropped |= forget(&key);
    }
    dropped
}

/// A remembered answer. `storage` is an optional capability, and a store that cannot be read is
/// worth exactly what an empty one is: the question gets asked again.
fn remembered(key: &str) -> Option<String> {
    match host::storage::get(key) {
        Ok(Some(value)) => {
            let value = value.trim().to_string();
            (!value.is_empty()).then_some(value)
        }
        _ => None,
    }
}

fn remember(key: &str, value: &str) {
    let _ = host::storage::set(key, value);
}

/// Drops a remembered answer, answering whether there was one to drop.
fn forget(key: &str) -> bool {
    let had = remembered(key).is_some();
    let _ = host::storage::delete(key);
    had
}

/// Forgets, for the opened project, which Apifox to import into and how to treat what already
/// exists, so the next upload asks again.
pub fn forget_answers(scope: &str) -> String {
    let mut cleared = Vec::new();
    if forget_project(scope) {
        cleared.push("项目 ID");
    }
    if forget(&decision_key(scope)) || forget(LEGACY_DECISION_KEY) {
        cleared.push("接口导入方式");
    }
    if forget(&schema_key(scope)) {
        cleared.push("数据模型导入方式");
    }
    if forget(&moved_key(scope)) {
        cleared.push("接口位置改变时的处理");
    }
    if forget(&placement_key(scope)) {
        cleared.push("每个模块的上传位置");
    }
    if cleared.is_empty() {
        "这个项目没有记住过 Apifox 项目 ID 和导入方式，下次上传会照常问。".to_string()
    } else {
        format!("已清除本项目记住的{}，下次上传会重新问。其它工程的答案不变。", cleared.join("、"))
    }
}

/// Whether an error says the network permission was refused. Asking for an id then would be cruel:
/// the upload would stop the same way, and the page where it is allowed is already open.
fn refused_permission(error: &Error) -> bool {
    matches!(error, Error::Denied(_)) || error.to_string().contains("权限")
}

/// Whether a refusal is about the project rather than the token or the document: the id is not a
/// project this token can write to.
fn refused_project(status: u16, said: &str) -> bool {
    status == 404
        || (status == 403 && ["privilege", "permission", "项目", "权限"].iter().any(|word| said.contains(word)))
}

/// What happens to an endpoint that already exists in Apifox. The ids are the import API's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Merge,
    Overwrite,
    Keep,
    Duplicate,
}

impl Decision {
    /// Offered in this order: merging first, since a scan of one controller describes part of an
    /// interface, and overwriting would blank what someone completed by hand in Apifox.
    const ALL: [Decision; 4] = [Decision::Merge, Decision::Overwrite, Decision::Keep, Decision::Duplicate];

    fn id(self) -> &'static str {
        match self {
            Self::Merge => "AUTO_MERGE",
            Self::Overwrite => "OVERWRITE_EXISTING",
            Self::Keep => "KEEP_EXISTING",
            Self::Duplicate => "CREATE_NEW",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Merge => "智能合并",
            Self::Overwrite => "覆盖所有字段",
            Self::Keep => "不导入",
            Self::Duplicate => "保留两者",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Merge => "保留 Apifox 里手工补充的内容，写入源码里有的部分",
            Self::Overwrite => "以源码为准重写已存在的接口",
            Self::Keep => "只新增 Apifox 里还没有的接口",
            Self::Duplicate => "已存在的保留，重复的接口另建一份",
        }
    }

    /// The same modes said for a data model: the differences are the fields, examples and
    /// descriptions someone adds in Apifox because the source has no place for them.
    fn model_detail(self) -> &'static str {
        match self {
            Self::Merge => "保留模型里手工补的字段和示例，写入源码里有的部分",
            Self::Overwrite => "以源码为准重写已存在的数据模型",
            Self::Keep => "只新增 Apifox 里还没有的数据模型",
            Self::Duplicate => "已存在的保留，重复的模型另建一份",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

fn looks_like_id(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// A response excerpt short enough to read in a balloon.
fn clip(text: &str) -> String {
    let mut out = text.chars().take(240).collect::<String>();
    if text.chars().count() > 240 {
        out.push('…');
    }
    out.trim().to_string()
}
