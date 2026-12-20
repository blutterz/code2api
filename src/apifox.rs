//! The upload: what the settings say, what the user is asked, what is sent, and what Apifox answered.
//!
//! The token never passes through here. The request carries the literal `{{secret:apifox_token}}`
//! and the host substitutes it on the way out, so no path in this plugin can print or store it.

use crate::openapi::Built;
use crate::route::Route;
use openidea_plugin::{Error, HttpRequest, HttpResponse, PickItem, host};
use serde_json::{Value, json};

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

/// What the import answered, in the words the balloon uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    created: u32,
    updated: u32,
    ignored: u32,
    failed: u32,
    errors: Vec<String>,
}

impl Outcome {
    /// One line, honest about partial failure: a run where anything failed never reads as a success.
    /// Every count is named, so a run that changed nothing says so instead of reading as one.
    pub fn line(&self) -> String {
        if self.changed() == 0 && self.errors.is_empty() {
            return "Apifox 里的接口没有变化：已与本次上传一致".to_string();
        }
        let mut out = format!("新增 {} 个、更新 {} 个、跳过 {} 个接口", self.created, self.updated, self.ignored);
        if self.failed > 0 {
            out.push_str(&format!("，{} 个失败", self.failed));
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
        self.created + self.updated + self.ignored + self.failed
    }

    /// Whether the line may be read as a success.
    fn ok(&self) -> bool {
        self.failed == 0 && self.errors.is_empty()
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
            errors,
        }
    }
}

/// Uploads `routes` as one OpenAPI document, asking the questions the settings left open, and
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
    task.report(1, Some(4), Some("生成 OpenAPI 文档"));
    let built = build(routes, &settings.folder);
    let Some(target) = settings.ask(scope, routes.len(), built.skipped.len(), title)? else {
        return Ok("已取消上传。".to_string());
    };
    if task.is_cancelled() {
        return Ok("已取消上传。".to_string());
    }
    task.report(2, Some(4), Some("请求 Apifox"));
    let outcome = match host::fetch(&settings.import_request(&built.doc, &target)) {
        Ok(response) => {
            task.report(3, Some(4), Some("读取结果"));
            Outcome::read(&response, scope)?
        }
        // The host drops an in-flight request once the task's cancel button is pressed.
        Err(Error::Cancelled) => return Ok("已取消上传。".to_string()),
        // The network capability is optional: show where to allow it rather than a bare denial.
        Err(Error::Denied(_)) => {
            let _ = host::open_permissions();
            return Err(Error::Failed(format!(
                "没有访问 {} 的权限：在刚打开的权限页里允许后重试",
                host_of(&settings.base)
            )));
        }
        Err(error) => return Err(error),
    };
    task.report(4, Some(4), Some("完成"));
    let mut line = outcome.line();
    if !built.skipped.is_empty() {
        line.push_str(&format!("；{} 个路径含未解析的占位符，未上传", built.skipped.len()));
    }
    if !built.notes.is_empty() {
        line.push_str(&format!("；{} 个类型没能完全展开", built.notes.len()));
    }
    if outcome.ok() { Ok(line) } else { Err(Error::Failed(format!("部分接口没有导入成功：{line}"))) }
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

/// Lists this token's Apifox projects and lets the user pick one for the opened project. Running the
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

/// What the settings page says. Nothing is required: a server left at 公网 SaaS is the public one,
/// and an empty import mode leaves that question in the upload, as before. Which Apifox project an
/// upload goes to is deliberately **not** here — the page has one scope per plugin, so a project id
/// written there would file a different project's interfaces in it.
#[derive(Clone, Debug, Default)]
struct Settings {
    base: String,
    /// The address written for a private deployment when it is not one that can be used. Such a
    /// setting stops an upload: sending the token to the public site instead would file this
    /// project's interfaces in an Apifox the user never chose.
    unusable: Option<String>,
    folder: String,
    mode: Option<Decision>,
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

    /// The questions still open, in order: which project, how to treat an endpoint that already
    /// exists, and the go-ahead. `Ok(None)` when the user dismissed one of them — they meant to
    /// stop, and reporting that back as a failure would say something that did not happen.
    fn ask(&self, scope: &str, count: usize, skipped: usize, title: &str) -> Result<Option<Target>, Error> {
        let Some(project) = self.project(scope)? else {
            return Ok(None);
        };
        let Some(decision) = self.decision(scope)? else {
            return Ok(None);
        };
        let mut asked = format!(
            "把 {title} 的 {count} 个接口上传到 Apifox 项目 {}？已存在的接口{}。",
            project_label(scope, &project),
            match decision {
                Decision::Overwrite => "会被覆盖",
                Decision::Merge => "将自动合并",
                Decision::Keep => "保持不变",
                Decision::Duplicate => "将另建新的",
            }
        );
        if !self.folder.is_empty() {
            asked.push_str(&format!("接口放进「{}」下。", self.folder));
        }
        asked.push_str("未匹配到的接口和数据模型不会被删除。");
        if skipped > 0 {
            asked.push_str(&format!("{skipped} 个路径含未解析的占位符，这次不会上传。"));
        }
        Ok(if host::confirm("上传到 Apifox", &asked)? { Some(Target { project, decision }) } else { None })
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
        if let Some(mode) = self.mode {
            return Ok(Some(mode));
        }
        if let Some(id) = remembered(&decision_key(scope))
            && let Some(chosen) = Decision::from_id(&id)
        {
            return Ok(Some(chosen));
        }
        let items: Vec<PickItem> = Decision::ALL
            .iter()
            .map(|kind| PickItem::new(kind.id(), kind.label()).description(kind.detail()))
            .collect();
        let Some(chosen) = host::pick("已存在的接口如何处理", &items)? else {
            return Ok(None);
        };
        let Some(chosen) = Decision::from_id(&chosen) else {
            return Ok(None);
        };
        remember(&decision_key(scope), chosen.id());
        Ok(Some(chosen))
    }

    /// The import call. `input` is the document as a JSON string, which is how the API takes one
    /// inline.
    fn import_request(&self, doc: &Value, target: &Target) -> HttpRequest {
        let body = json!({
            "input": doc.to_string(),
            "options": {
                "endpointOverwriteBehavior": target.decision.id(),
                "schemaOverwriteBehavior": target.decision.id(),
                "prependBasePath": false,
                "updateFolderOfChangedEndpoint": false,
                // Hard-coded: a scan that missed a controller must never delete the interfaces it missed.
                "deleteUnmatchedResources": false,
            },
        });
        let url = format!("{}/v1/projects/{}/import-openapi?locale=zh-CN", self.base, target.project);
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

    /// Headers every call to Apifox carries, including the placeholder the host fills with the
    /// token. This is the only place the `Authorization` header is built.
    fn signed(&self, request: HttpRequest) -> HttpRequest {
        request
            .header("Accept", "application/json")
            .header("X-Apifox-Api-Version", API_VERSION)
            .header("Authorization", &format!("Bearer {{{{secret:{TOKEN}}}}}"))
    }
}

/// Where this upload goes, once the settings and the questions have agreed.
struct Target {
    project: String,
    decision: Decision,
}

/// One Apifox project, as the list names it.
struct Project {
    id: String,
    name: Option<String>,
    team: Option<String>,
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

/// The name of the project remembered under `project_key`, from the list it was picked out of.
fn name_key(scope: &str) -> String {
    namespaced("project-name", scope)
}

/// A project id as it should be said to a person: with its name when this project picked one
/// from Apifox's list, alone when the id was typed or remembered before names were kept.
fn project_label(scope: &str, id: &str) -> String {
    match remembered(&name_key(scope)) {
        Some(name) => format!("「{name}」({id})"),
        None => id.to_string(),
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
        cleared.push("导入方式");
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
            Self::Merge => "自动合并",
            Self::Overwrite => "覆盖已有",
            Self::Keep => "跳过已有",
            Self::Duplicate => "另建新的",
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
