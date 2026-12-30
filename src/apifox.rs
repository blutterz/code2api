//! The upload: what the settings say, what the user is asked, what is sent, and what Apifox answered.
//!
//! The token never passes through here. The request carries a literal `{{secret:…}}` placeholder
//! and the host substitutes it on the way out, so no path in this plugin can print or store it. Each
//! normalized Apifox server has its own placeholder name; the old shared `apifox_token` is only
//! usable after the user explicitly binds it to one server address.

use crate::mapping::{self, Cell, Mapping, Row};
use crate::openapi::Built;
use crate::remote;
use crate::resolve::module_of;
use crate::route::Route;
use openidea_plugin::{Error, HttpRequest, HttpResponse, LogLevel, PickItem, host};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::{Cell as Flag, RefCell};
use std::collections::{BTreeMap, BTreeSet};

/// Where Apifox's open API lives, unless the settings name another one.
const SAAS: &str = "https://api.apifox.com";
/// The open API version every request declares. Apifox answers `422 Invalid Parameter` for a value
/// it does not serve, and the version it documents as supported is this one.
const API_VERSION: &str = "2024-03-28";
/// The legacy shared secret the user enters under Settings › Plugins. It is addressed as a server
/// credential only after [`LEGACY_OWNER_KEY`] records which normalized server it belongs to.
const TOKEN: &str = "apifox_token";
/// The secret group holding one token per normalized server address (API 1.26).
const TOKEN_GROUP: &str = "apifox_servers";
/// Storage key naming the one normalized server the legacy [`TOKEN`] is bound to.
const LEGACY_OWNER_KEY: &str = "apifox-token-server";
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
    pub created: u32,
    pub updated: u32,
    pub ignored: u32,
    pub failed: u32,
    pub models_created: u32,
    pub models_updated: u32,
    pub models_ignored: u32,
    pub models_failed: u32,
    /// The directories Apifox made or refused: the difference between a batch that landed where the
    /// picker said and one that landed flat in the root. Said when it is not zero, so an import that
    /// quietly ignored the folder an upload asked for is visible in the summary.
    pub folders_created: u32,
    pub folders_failed: u32,
    pub model_folders_created: u32,
    pub model_folders_failed: u32,
    pub errors: Vec<String>,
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
            out.push_str(&match (self.folders_created, self.model_folders_created) {
                (0, models) => format!("；新建数据模型目录 {models} 个"),
                (endpoints, 0) => format!("；新建接口目录 {endpoints} 个"),
                (endpoints, models) => format!("；新建接口目录 {endpoints} 个、数据模型目录 {models} 个"),
            });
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

    /// Whether the import answered anything at all: every counter Apifox filled in. Reading it as
    /// 「没有变化」 is a claim about the project, not about this run's failures, so it only holds when
    /// the models and the directories it made are counted as well — a round that changed three data
    /// models, or lost one folder, did not leave the project as it found it.
    fn changed(&self) -> u32 {
        self.created
            + self.updated
            + self.ignored
            + self.failed
            + self.models_created
            + self.models_updated
            + self.models_ignored
            + self.models_failed
            + self.folders_created
            + self.folders_failed
            + self.model_folders_created
            + self.model_folders_failed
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
    pub(crate) fn merge(&mut self, other: &Outcome) {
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

    /// The counters of one import answer, or the reason the answer cannot be read. A project this
    /// token cannot write to is not worth keeping: `read` drops it from the project's file so the
    /// next upload picks another one.
    fn read(response: &HttpResponse, settings: &Settings, project: &str) -> Result<Self, Error> {
        let text = response.text();
        if !matches!(response.status, 200..=299) {
            let said = refused(response);
            let mut hint = String::new();
            // The API version gate is the failure that outlives a release: say what to change.
            if said.contains("版本号") && said.contains("失效") {
                hint.push_str("（Apifox 的开放 API 版本号变了，插件需要跟上）");
            }
            if refused_project(response.status, &said) && settings.forget_project(project) {
                hint.push_str(&format!("（{} 里记住的项目 ID 已清除，下次上传会重新选）", mapping::PATH));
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

/// Who an upload may ask its questions of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The person, in the IDE: every answer the settings and the project's file leave open goes to a
    /// dialog, and a dialog the host closes stops the run.
    #[default]
    Live,
    /// Nobody: an agent driving the upload from outside the window. A question left open is a refusal
    /// to guess, not a prompt — the host forbids prompts there anyway, so this mode is what makes the
    /// stop say which answer is owed rather than failing with an opaque `Invalid`.
    Headless,
}

/// Uploads `routes` as one import per Apifox target, asking the questions the settings left open, and
/// answers the line to show when it finished. `build` turns the routes and the two folders into the
/// document: the caller owns the parsed project, this module only sends what it is handed.
/// `scope` is the opened project's root, which is what a remembered answer belongs to.
/// `report` hears each batch as it answers, including the one that never did: the balloon says the
/// run's total once, and the table under [`crate::results`] is what keeps the parts readable.
pub fn upload(
    scope: &str,
    routes: &[Route],
    title: &str,
    build: &mut dyn FnMut(&[Route], &str, &str) -> Built,
    report: &mut dyn FnMut(&str, &Outcome),
) -> Result<String, Error> {
    run(scope, routes, title, Mode::Live, build, report)
}

/// [`upload`] asked to run without anyone to answer: the agent's path. Same questions, same requests,
/// and a stop that lists what is still owed instead of saying 已取消.
pub fn upload_headless(
    scope: &str,
    routes: &[Route],
    title: &str,
    build: &mut dyn FnMut(&[Route], &str, &str) -> Built,
    report: &mut dyn FnMut(&str, &Outcome),
) -> Result<String, Error> {
    run(scope, routes, title, Mode::Headless, build, report)
}

/// What a headless upload over `routes` would stop on: every question nobody has answered yet, said as
/// the thing to go and fix. The same fold the run reads its answers from — the page, then the project's
/// file over it — so this cannot name a question the upload would not ask.
///
/// It asks nothing and calls nothing: no dialog, and no read of Apifox's lists to turn a written name
/// into an id. An agent should learn what is missing before it tries, not spend the token on a run that
/// cannot finish. A file this cannot parse answers with nothing, since the upload itself says what is
/// wrong with a file it cannot read.
pub fn owed(scope: &str, routes: &[Route]) -> Vec<String> {
    let Ok(settings) = Settings::read(scope, Mode::Headless) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let credential = credential_for(&settings.base);
    if !credential.ready() {
        out.push(credential_message(&settings.base, &credential));
    }
    let map = settings.map.borrow();
    if !map.project.filled() {
        out.push(format!("{} 里没有 project：这批接口传到哪个 Apifox 项目", mapping::PATH));
    }
    for (asked, written, key, title) in [
        (settings.mode, map.overwrite.as_str(), "overwrite", "已存在的接口如何处理"),
        (settings.schema_mode, map.schema_overwrite.as_str(), "schema-overwrite", "已存在的数据模型如何处理"),
    ] {
        // The same fold the run reads: the page's answer, then the file's under it, then the question.
        if asked.is_none() && Decision::from_id(written).is_none() {
            out.push(format!("{} 里没有 {key}：{title}", mapping::PATH));
        }
    }
    if settings.moved.is_none() && !matches!(map.moved.as_str(), "MOVE" | "KEEP") {
        out.push(format!("{} 里没有 moved：接口换了路径要不要挪它在 Apifox 里的位置", mapping::PATH));
    }
    // A module answers for itself only when a row names it: a parent's row pins a destination without
    // claiming to have placed the rest, which is why the questions go out for it.
    let loose = routes
        .iter()
        .map(|route| route.module.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|module| !map.placed(module))
        .collect::<Vec<_>>();
    if !loose.is_empty() {
        let named = loose.iter().map(|module| format!("「{module}」")).collect::<Vec<_>>().join("、");
        out.push(format!(
            "{named} 在 {} 里还没有自己的一行：接口目录、数据模型目录、模块和分支都没人答过",
            mapping::PATH
        ));
    }
    // A destination the file states as a number can be weighed against what a person agreed to without
    // asking anything, so it belongs here: an upload from outside the window refuses it either way, and
    // learning it now costs no request. A cell written in words is resolved by the run itself, which is
    // where that one gets stopped.
    let kept = remote::trusted(scope);
    let elsewhere = routes
        .iter()
        .map(|route| route.module.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|module| {
            let cell = map.row_for(module).map_or(&map.project, |row| row.project.or_above(&map.project));
            looks_like_id(cell.value.trim()) && !agrees(&kept, &settings.base, &cell.value)
        })
        .map(|module| format!("「{module}」"))
        .collect::<Vec<_>>();
    if !elsewhere.is_empty() {
        out.push(format!(
            "{} 要去的 Apifox 项目在这台机器上没人确认过：先在 IDE 里手动传一次，或用 code2api: 选择上传到哪个 Apifox 项目 认下它",
            elsewhere.join("、")
        ));
    }
    out
}

/// Whether a destination is one a person agreed to on this machine. Only a project named by number
/// counts: the words in a cell are read off the same file this record exists to check, so trusting them
/// would be the token asking its own permission.
pub fn agrees(kept: &[(String, String)], base: &str, cell: &str) -> bool {
    let cell = cell.trim();
    looks_like_id(cell) && kept.iter().any(|(where_, known)| where_ == base && known == cell)
}

/// The address an upload would write to and the destinations a person agreed to there, for the table
/// that shows where a batch is bound without asking anything of Apifox.
pub fn trust_book(scope: &str) -> (String, Vec<(String, String)>) {
    match Settings::read(scope, Mode::Headless) {
        Ok(settings) => (settings.base, remote::trusted(scope)),
        Err(_) => (String::new(), Vec::new()),
    }
}

/// The batch an upload would send, spelled so that a preview and the run can be compared: the interfaces
/// as `METHOD /path`, the project each module's batch is bound to as the file writes it, and the file's
/// own size and time. Read off the disk, the way an upload reads it, so an answer changed after the
/// preview shows up here as a different batch rather than as one that was already shown.
pub fn fingerprint(scope: &str, routes: &[Route]) -> String {
    let Ok(settings) = Settings::read(scope, Mode::Headless) else {
        return String::new();
    };
    let map = settings.map.borrow();
    let mut lines = vec![settings.base.clone()];
    lines.push(match mapping::Mapping::stamp(scope) {
        Some((bytes, mtime)) => format!("file {bytes} {}", mtime.unwrap_or_default()),
        None => "file none".to_string(),
    });
    lines.extend(routes.iter().map(|route| route.module.as_str()).collect::<BTreeSet<_>>().into_iter().map(|module| {
        let cell = map.row_for(module).map_or(&map.project, |row| row.project.or_above(&map.project));
        format!("{module} → {}|{}", cell.value, cell.named)
    }));
    lines.extend(
        routes
            .iter()
            .map(|route| format!("{} {}", route.method.as_deref().unwrap_or("ANY"), route.path))
            .collect::<BTreeSet<_>>(),
    );
    lines.join("\n")
}

fn run(
    scope: &str,
    routes: &[Route],
    title: &str,
    mode: Mode,
    build: &mut dyn FnMut(&[Route], &str, &str) -> Built,
    report: &mut dyn FnMut(&str, &Outcome),
) -> Result<String, Error> {
    if routes.is_empty() {
        return Ok("这个范围内没有扫描到接口。".to_string());
    }
    let settings = Settings::read(scope, mode)?;
    settings.usable()?;
    ensure_credential(&settings.base, mode)?;
    let task = host::begin_task("上传接口到 Apifox", true);
    let Some(answers) = settings.answers()? else {
        return settings.halt("已取消上传。");
    };
    if let Some(said) = settings.unmapped(routes, &answers)? {
        return settings.halt(&said);
    }
    // One document per target: the data models a batch names travel with it, so a module that
    // belongs to another Apifox project never files this one's types in it either.
    let Some((groups, unreadable, ambiguous)) = settings.groups(routes, &answers)? else {
        return settings.halt("已取消上传。");
    };
    let batches: Vec<Batch> = groups
        .into_iter()
        .map(|(target, list)| {
            let modules = list.iter().map(|r| r.module.as_str()).collect::<BTreeSet<_>>();
            let built = build(&list, &target.place.folder, &target.place.models_folder);
            Batch { label: settings.batch_label(&target, &modules), routes: list.len(), target, built }
        })
        .collect();
    let steps = 3 + batches.len() as u32;
    task.report(2, Some(steps), Some("生成 OpenAPI 文档"));
    let skipped = told(&batches, |b| &b.built.skipped, "路径含未解析的占位符，未上传");
    // A type the source left vague is not a failed upload, so it is logged rather than said on
    // screen: `R<*>` says the controller never named it, and a count beside 新增 34 reads as a loss.
    told(&batches, |b| &b.built.notes, "类型没能完全展开");
    // A destination nobody has agreed to stops a run that has no screen to ask on. The project's own
    // file may name any project the token reaches, and the host's confirmation for the tool repeats the
    // tool's description instead of the places about to be written, so the file cannot stand in for a
    // person: the batch waits until one has said yes to that project in the IDE.
    if mode == Mode::Headless
        && let Some(said) = settings.unconfirmed(&batches)
    {
        return Err(Error::Failed(said));
    }
    if task.is_cancelled() || !settings.confirm(title, &batches, skipped, unreadable, &ambiguous)? {
        return settings.halt("已取消上传。");
    }
    // The go-ahead named every destination this run would write, so agreeing to it is what makes those
    // places this machine's answer. Only a run a person watched records them.
    if mode == Mode::Live {
        settings.trust_targets(&batches);
    }
    let total = batches.len();
    let mut done = Outcome::default();
    let mut lines: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for (index, batch) in batches.iter().enumerate() {
        if total > 1 {
            task.report(3 + index as u32, Some(steps), Some(&format!("导入第 {} / {} 批", index + 1, total)));
        }
        let outcome = match settings.import_once(&batch.built.doc, &batch.target) {
            Ok(outcome) => outcome,
            // The host drops an in-flight request once the task's cancel button is pressed.
            Err(Error::Cancelled) => return settings.halt("已取消上传。"),
            Err(error) => {
                let which = if total > 1 {
                    format!("第 {} 批（{}）", index + 1, batch.label)
                } else {
                    "本次上传".to_string()
                };
                // The row is named as the batch is named everywhere else, and says no interface failed:
                // the request never reached Apifox, which is its own thing and belongs to the 错误 cell.
                report(
                    &batch.label,
                    &Outcome { errors: vec![format!("这批没有导入成功：{error}")], ..Default::default() },
                );
                let before = if index > 0 {
                    format!("前面 {} 批已导入：{}\n", index, done.line())
                } else {
                    String::new()
                };
                return Err(Error::Failed(format!("{before}{which}没有导入成功：{error}")));
            }
        };
        report(&batch.label, &outcome);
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
    if settings.unwritten.get() {
        line.push_str(&format!("；这次选好的去处没写进 {}（没给写工程文件的权限），下次上传会重新问", mapping::PATH));
    }
    if !partial && done.ok() {
        Ok(line)
    } else {
        Err(Error::Failed(format!("部分接口没有导入成功：{line}")))
    }
}

/// Writes out what the build gave up on, one log line per distinct sentence, and answers with how
/// many there were. The name of the type that stopped the reader is the part worth keeping, and it
/// belongs to the log: the one fixing the reader wants the sentence, and the caller decides whether
/// the count is worth a place on screen too.
fn told(batches: &[Batch], which: fn(&Batch) -> &Vec<String>, why: &str) -> usize {
    let mut said: Vec<&String> = Vec::new();
    for batch in batches {
        for line in which(batch) {
            if !said.contains(&line) {
                said.push(line);
            }
        }
    }
    for line in &said {
        host::log(LogLevel::Warn, &format!("code2api: {why}：{line}"));
    }
    said.len()
}

/// Which credential a normalized server address resolves to. The old shared token is never sent
/// merely because it exists: it only counts for the one address the user explicitly bound it to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Credential {
    PerServer(String),
    Legacy,
    LegacyUnbound,
    LegacyBoundElsewhere(String),
    Missing,
}

impl Credential {
    fn secret(&self) -> Option<&str> {
        match self {
            Self::PerServer(name) => Some(name),
            Self::Legacy => Some(TOKEN),
            _ => None,
        }
    }

    fn ready(&self) -> bool {
        self.secret().is_some()
    }
}

/// The secret name for one normalized server address. The entry is a stable readable slug plus a
/// 64-bit hash, because a secret group entry must be a short lower-case item id.
fn credential_secret(base: &str) -> String {
    format!("{TOKEN_GROUP}/{}", server_entry(base))
}

fn server_entry(base: &str) -> String {
    let mut slug = String::new();
    for ch in base.strip_prefix("https://").unwrap_or(base).chars() {
        let ch = ch.to_ascii_lowercase();
        if ch.is_ascii_alphanumeric() || ch == '.' {
            slug.push(ch);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_matches(['-', '.']);
    let slug = if slug.is_empty() { "server" } else { slug };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in base.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{slug}-{hash:016x}")
}

/// The per-server secret placeholder name for `url`, exposed so tests and callers can prepare or
/// inspect the entry without knowing the hash spelling.
pub fn server_secret_name(url: &str) -> Option<String> {
    server_of(url).map(|base| credential_secret(&base))
}

fn token_owner() -> Option<String> {
    remembered(LEGACY_OWNER_KEY).and_then(|owner| server_of(&owner))
}

fn credential_for(base: &str) -> Credential {
    let name = credential_secret(base);
    if host::secret_is_set(&name) {
        return Credential::PerServer(name);
    }
    if host::secret_is_set(TOKEN) {
        return match token_owner() {
            None => Credential::LegacyUnbound,
            Some(owner) if owner == base => Credential::Legacy,
            Some(owner) => Credential::LegacyBoundElsewhere(owner),
        };
    }
    Credential::Missing
}

fn credential_message(base: &str, credential: &Credential) -> String {
    match credential {
        Credential::Missing => format!(
            "还没有拿到 Apifox 访问令牌：在刚打开的 code2api 插件页里填写 {TOKEN} 并运行\
             「code2api: 绑定或保存当前服务器的 Apifox 令牌」绑定当前服务器，\
             或为当前服务器 {base} 单独保存令牌，并允许使用钥匙串"
        ),
        Credential::LegacyUnbound => format!(
            "已保存的旧版 Apifox 令牌（{TOKEN}）还没有绑定服务器地址：它不会发给 {base}。\
             请先运行「code2api: 绑定或保存当前服务器的 Apifox 令牌」明确绑定，或为当前服务器单独保存令牌"
        ),
        Credential::LegacyBoundElsewhere(owner) => format!(
            "已保存的旧版 Apifox 令牌（{TOKEN}）已绑定到 {owner}：它不会发给当前服务器 {base}。\
             请为当前服务器运行「code2api: 绑定或保存当前服务器的 Apifox 令牌」单独保存令牌"
        ),
        Credential::PerServer(_) | Credential::Legacy => String::new(),
    }
}

/// Stops before anything is built or sent when the current normalized server has no credential.
/// A capability the user never granted reads exactly like an empty token, and the plugin cannot
/// tell the two apart; the page this opens holds both the field and the switches.
fn ensure_credential(base: &str, mode: Mode) -> Result<(), Error> {
    let credential = credential_for(base);
    if credential.ready() {
        return Ok(());
    }
    if mode == Mode::Live {
        match credential {
            Credential::Missing => {
                let _ = host::open_permissions();
            }
            Credential::LegacyUnbound | Credential::LegacyBoundElsewhere(_) => {
                let _ = host::open_settings(Some(PAGE));
            }
            Credential::PerServer(_) | Credential::Legacy => {}
        }
    }
    Err(Error::Invalid(credential_message(base, &credential)))
}

/// The settings that choose the server, without needing an open project. `Err` carries the
/// normalization error for an unusable private address.
fn configured_base() -> Result<String, Error> {
    let url = trimmed("baseUrl");
    let private = host::setting_string("server").as_deref() == Some("private");
    match (private, server_of(&url)) {
        (true, Some(base)) => Ok(base),
        (true, None) => Err(unusable_error(&url)),
        (false, _) => Ok(SAAS.to_string()),
    }
}

/// Explicitly saves or binds a token for the currently configured normalized server. An old shared
/// token is only bound to one address after the user confirms; other addresses get their own secret
/// entry, entered here and stored write-only through the host.
pub fn bind_token() -> Result<String, Error> {
    let base = configured_base().inspect_err(|_| {
        let _ = host::open_settings(Some(PAGE));
    })?;
    if host::secret_is_set(TOKEN) {
        match token_owner() {
            None => {
                let question = format!(
                    "已保存的旧版 Apifox 令牌还没有绑定服务器地址。\n把它绑定到当前服务器 {base}？\n\
                     绑定后它只会发送到这个地址；切换到别的服务器时需要为那台服务器单独保存令牌。"
                );
                if host::confirm("绑定 Apifox 令牌", &question)? {
                    host::storage::set(LEGACY_OWNER_KEY, &base)
                        .map_err(|error| Error::Failed(format!("保存令牌绑定失败：{error}")))?;
                    return Ok(format!("已把已保存的旧版 Apifox 令牌绑定到 {base}；它只会发送到这个地址。"));
                }
            }
            Some(owner) if owner == base => {
                return Ok(format!("已保存的旧版 Apifox 令牌已经绑定到 {base}。"));
            }
            Some(_) => {}
        }
    }
    let prompt = format!("为当前服务器 {base} 保存 Apifox 访问令牌（只会发送到这个地址）");
    let Some(typed) = host::input(&prompt, None)? else {
        return Ok("没有保存令牌，当前服务器的凭据未改变。".to_string());
    };
    let token = typed.trim();
    if token.is_empty() {
        return Err(Error::Invalid("Apifox 访问令牌不能为空".to_string()));
    }
    let name = credential_secret(&base);
    host::secret_set(&name, token).map_err(|error| match error {
        Error::Denied(_) => {
            let _ = host::open_permissions();
            Error::Failed(format!("没有保存令牌的权限：在刚打开的权限页里允许使用钥匙串后重试（{error}）"))
        }
        other => Error::Failed(format!("保存 {base} 的令牌失败：{other}")),
    })?;
    Ok(format!("已为 {base} 保存 Apifox 访问令牌；它只会发送到这个地址。"))
}

fn unusable_error(url: &str) -> Error {
    if url.is_empty() {
        return Error::Invalid("「私有化部署」的服务器地址还没填：填成 https://apifox.example.com".to_string());
    }
    Error::Invalid(format!("「私有化部署」的服务器地址 {url:?} 不是一个 https 地址：填成 https://apifox.example.com"))
}

/// Checks the token the way the command means: is it accepted, and can this project's
/// Apifox project be reached with it? Two small reads, and nothing is written either way.
pub fn check(scope: &str) -> Result<String, Error> {
    let settings = Settings::read(scope, Mode::Live)?;
    settings.usable()?;
    ensure_credential(&settings.base, Mode::Live)?;
    let me = settings.get("/api/v1/current-user", None)?;
    let named = ["name", "nickname"]
        .iter()
        .filter_map(|key| me.get("data").and_then(Value::as_object)?.get(*key)?.as_str())
        .find(|name| !name.trim().is_empty());
    let mut line = match named {
        Some(name) => format!("令牌有效：{}。", name.trim()),
        None => "令牌有效：Apifox 认这个令牌。".to_string(),
    };
    // The project the answers name is the one thing a person wants confirmed before an upload, and
    // this command is where it is read out — the file it is written in says the same, in an id.
    match settings.chosen() {
        Some(id) if looks_like_id(&id) => {
            settings.get(&format!("/api/v1/projects/{id}/settings"), Some(&id))?;
            let name = settings
                .list_projects()
                .ok()
                .and_then(|rows| rows.into_iter().find(|row| row.id == id).and_then(|row| row.name));
            line.push_str(&match name {
                Some(name) => format!("本项目上传到「{name}」({id})，可以访问。"),
                None => format!("项目 {} 也可以访问。", settings.project_label(&id)),
            });
        }
        _ => line.push_str("本项目还没有选择 Apifox 项目：用「code2api: 选择上传到哪个 Apifox 项目」，或上传时选。"),
    }
    line.push_str(&format!("上传的去处记在 {} 里，可以直接改，删掉就是重新问。", mapping::PATH));
    Ok(line)
}

/// Which Apifox project this workspace uploads to.
pub fn choose_project(scope: &str) -> Result<String, Error> {
    let settings = Settings::read(scope, Mode::Live)?;
    settings.usable()?;
    ensure_credential(&settings.base, Mode::Live)?;
    let before = settings.chosen();
    let chosen = settings.pick_project(before.as_deref())?;
    if let Some(id) = chosen.as_deref() {
        // A name picked out of Apifox's own list is the person saying which project this is, on the
        // address the settings point at. That is the confirmation an upload from outside needs.
        remote::trust(scope, &settings.base, id);
    }
    Ok(match chosen {
        Some(id) => format!("本项目的接口上传到 Apifox 项目 {}。", settings.project_label(&id)),
        None => match before {
            Some(id) => format!("未更改，本项目仍上传到 Apifox 项目 {}。", settings.project_label(&id)),
            None => "没有选择项目：上传时会再问。".to_string(),
        },
    })
}

/// Opens the project's answer file, writing the blank one first when there is none: the answers are
/// only editable if a person can find them. Needs `project.write` to create it, not to read it.
pub fn open_mapping(scope: &str) -> Result<String, Error> {
    let fresh = !Mapping::written(scope);
    if fresh {
        Mapping::default().store(scope)?;
    }
    let path = format!("{scope}/{}", mapping::PATH);
    host::open_location(&path, 0, 0).map_err(|error| Error::Failed(format!("打开 {path} 失败：{error}")))?;
    Ok(match fresh {
        true => format!("这个工程还没写过去处：新建了空的 {}，也可以什么都不填、上传时选。", mapping::PATH),
        false => format!("已打开 {}：改完直接上传就按改后的走。", mapping::PATH),
    })
}

/// Puts the ids behind the words of the project's answer file: a cell written as a name is looked up in
/// the list Apifox shows for it and rewritten as that id, with the name the list uses kept beside it.
/// The table can then show both halves, and the upload reads the number it files by. A word no list
/// carries is left exactly as written — that is what a directory this project has yet to build looks
/// like, and the upload creates it. The lines out say which answers stayed words, for the table to say.
pub fn complete(scope: &str, map: &mut Mapping) -> Result<Vec<String>, Error> {
    let settings = Settings::read(scope, Mode::Live)?;
    settings.usable()?;
    let credential = credential_for(&settings.base);
    if !credential.ready() {
        return Ok(vec![credential_message(&settings.base, &credential)]);
    }
    let mut out = Vec::new();
    let mut top = String::new();
    if map.project.filled() {
        match settings.project_id(&map.project.value) {
            Some(id) => {
                let named = kept(&map.project, &id);
                map.project.set(&id, &named);
                top = id;
            }
            None => {
                out.push(format!(
                    "项目「{}」在这台服务器的项目列表里没有：写回 ID，或用「选择 Apifox 项目」",
                    map.project.value.trim()
                ));
            }
        }
    }
    // One set of lists per project: rows usually share it, and four requests each would be a lot of
    // asking for the same four answers.
    let mut listed: BTreeMap<String, Lists> = BTreeMap::new();
    for row in &mut map.rows {
        let mut project = top.clone();
        if row.project.filled() {
            match settings.project_id(&row.project.value) {
                Some(id) => {
                    let named = kept(&row.project, &id);
                    row.project.set(&id, &named);
                    project = id;
                }
                None => {
                    out.push(format!(
                        "模块「{}」的项目「{}」列表里没有：这一行先不动",
                        row.module,
                        row.project.value.trim()
                    ));
                    continue;
                }
            }
        }
        if project.is_empty() {
            for cell in [&row.apifox_module, &row.folder, &row.schema_folder, &row.branch] {
                if cell.filled() && !looks_like_id(cell.value.trim()) {
                    out.push(format!("「{}」先按名字留着：这一行还没有 Apifox 项目", cell.value.trim()));
                }
            }
            continue;
        }
        let lists = listed.entry(project.clone()).or_insert_with(|| Lists::new(&settings, &project));
        for (which, cell) in [
            (Which::Module, &mut row.apifox_module),
            (Which::Endpoint, &mut row.folder),
            (Which::Schema, &mut row.schema_folder),
            (Which::Branch, &mut row.branch),
        ] {
            fill(&mut out, cell, which, lists);
        }
    }
    Ok(out)
}

/// The table's 编辑这一行: the questions an upload asks, asked for one module, and written into its
/// row. The file is left alone until every question is answered — a row half-filled by a dismissed pick
/// would place the next upload somewhere nobody chose. A row's own answers are read first, so the
/// questions start where the row stands and its directories are offered as they are today; the cells it
/// already had are then replaced rather than left alone, which is the difference between this and an
/// upload. `Ok(None)` is a question the person closed.
pub fn edit_row(scope: &str, map: &mut Mapping, at: usize) -> Result<Option<String>, Error> {
    let settings = Settings::read(scope, Mode::Live)?;
    settings.usable()?;
    ensure_credential(&settings.base, Mode::Live)?;
    if at >= map.rows.len() {
        return Err(Error::Failed("这一行已经不在了：按「重新读取」再看一次".to_string()));
    }
    let module = map.rows[at].module.clone();
    // The first question, because it decides where the other four are read from: a row may bind its
    // module to another Apifox project than the rest of this one, and its 接口目录 and 分支 are names in
    // that project's trees. What it says now is named in the question, so keeping it is one Enter.
    let now = [&map.rows[at].project, &map.project]
        .into_iter()
        .find_map(|cell| settings.project_id(&cell.value).or_else(|| settings.project_id(&cell.named)));
    let Some((project, named)) = settings.ask_project(now.as_deref())? else { return Ok(None) };
    let mut lists = Lists::new(&settings, &project);
    let from = settings.pinned(&module, &mut lists);
    let asked = match module.is_empty() {
        true => "全部模块".to_string(),
        false => module.clone(),
    };
    let Some(place) = lists.pick(&asked, &from, true)? else { return Ok(None) };
    let top = Cell { value: project, named };
    let row = &mut map.rows[at];
    row.project = top.clone();
    for cell in [&mut row.apifox_module, &mut row.folder, &mut row.schema_folder, &mut row.branch] {
        *cell = Cell::default();
    }
    pin(row, &top, &place);
    Ok(Some(format!(
        "「{asked}」这一行改好：模块 {} · 接口 {} · 数据模型 {} · 分支 {}",
        place.said(Which::Module),
        place.said(Which::Endpoint),
        place.models_said(),
        place.said(Which::Branch),
    )))
}

/// One answer put right against the list it names. An id that already has its name beside it is the
/// finished thing and asks nothing; a word, or an id nobody has explained yet, goes to the list. What
/// the list cannot answer stays as written, since a directory that is not there yet is an answer.
fn fill(out: &mut Vec<String>, cell: &mut Cell, which: Which, lists: &mut Lists) {
    let typed = cell.value.trim().to_string();
    if typed.is_empty() || (looks_like_id(&typed) && !cell.named.trim().is_empty()) {
        return;
    }
    let known = lists.ambiguous.len();
    let Some((id, named)) = lists.resolve(&typed, which) else {
        out.push(match lists.ambiguous.len() == known {
            true => format!("{}「{typed}」在 Apifox 里还没有：上传时按新建算", title_of(which)),
            false => format!("{}「{typed}」在 Apifox 里有同名多个：名字留着，上传时会问你选哪个", title_of(which)),
        });
        return;
    };
    let id = id.to_string();
    let named = match named.trim().is_empty() {
        true => kept(cell, &id),
        false => named,
    };
    cell.set(&id, &named);
}

/// The name that belongs with an answer: the one already written when the id did not move, the word
/// that was typed when it did.
fn kept(cell: &Cell, id: &str) -> String {
    match cell.value.trim() == id {
        true => cell.named.trim().to_string(),
        false => cell.value.trim().to_string(),
    }
}

/// What a column of the table is called, for the line that says an answer stayed a word.
fn title_of(which: Which) -> &'static str {
    match which {
        Which::Endpoint => "接口目录",
        Which::Schema => "数据模型目录",
        Which::Module => "Apifox 模块",
        Which::Branch => "分支",
    }
}

/// What the settings page says, over the project's own answer file. Nothing is required: a server left
/// at 公网 SaaS is the public one, an empty import mode leaves that question in the upload, and a
/// project with no `.openidea/code2api.toml` yet sends every controller to the one target the answers
/// name — which is all a first run needs.
#[derive(Debug, Default)]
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
    /// The opened project's root, which the answer file is read and written under.
    scope: String,
    /// What this project uploads where — the settings' table's replacement, and the old
    /// remembered-answer store's. `RefCell` because an answer is written the moment it is given,
    /// while the questions themselves are asked from `&self`.
    map: RefCell<Mapping>,
    /// Whether an answer failed to reach the file: reported once at the end, since an upload that
    /// worked should not stop over a memory the next one will have to re-ask.
    unwritten: Flag<bool>,
    /// Whether `storage` still holds answers this project has not moved into its file yet. Dropped
    /// with the first answer that is written down, so the file becomes the only memory.
    legacy: Flag<bool>,
    /// Whether this run started from the answers this machine remembered for the same repository:
    /// the go-ahead says so, since answers the person never typed are about to send documents.
    prefilled: Flag<bool>,
    /// Whether anyone is there to answer. Headless, the three questions below refuse instead of asking.
    asking: Mode,
    /// What a headless run refused to ask, in the order it came up: the answer the caller needs, which
    /// is the list of questions still owed rather than one shared sentence about a cancel.
    refused: RefCell<Vec<String>>,
    /// This token's projects, read once: the file may answer with a name instead of a number, and every
    /// question that reads that answer looks it up in the same list.
    listed: RefCell<Option<Vec<Project>>>,
}

impl Settings {
    /// Reads the page, then the project's file over it. A file the plugin cannot parse stops the run:
    /// the answers in it would otherwise be overwritten by ones asked again.
    fn read(scope: &str, asking: Mode) -> Result<Self, Error> {
        let url = trimmed("baseUrl");
        let private = host::setting_string("server").as_deref() == Some("private");
        let (base, unusable) = match (private, server_of(&url)) {
            (true, Some(base)) => (base, None),
            (true, None) => (SAAS.to_string(), Some(url.clone())),
            (false, _) => (SAAS.to_string(), None),
        };
        let mut map = mapping::Mapping::load(scope)?;
        let legacy = seed_legacy(&mut map, scope);
        // A checkout with no answer file of its own may belong to a repository this machine has
        // answered for — another clone, or a linked worktree. Those answers start the run; a file
        // that exists (even an emptied one) is the project speaking for itself, and outranks memory.
        let seeded = (!map.filled() && !mapping::Mapping::written(scope)).then(|| remote::remembered(scope)).flatten();
        let prefilled = seeded.is_some();
        if let Some(seeded) = seeded {
            map = seeded;
        }
        Ok(Self {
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
            scope: scope.to_string(),
            map: RefCell::new(map),
            unwritten: Flag::new(false),
            legacy: Flag::new(legacy),
            prefilled: Flag::new(prefilled),
            asking,
            refused: RefCell::new(Vec::new()),
            listed: RefCell::new(None),
        })
    }

    /// The projects this token reaches, read at most once per run. A failure is not remembered: the
    /// next question may reach the network where this one could not.
    fn projects(&self) -> Result<Vec<Project>, Error> {
        if let Some(rows) = self.listed.borrow().as_ref() {
            return Ok(rows.clone());
        }
        let rows = self.list_projects()?;
        *self.listed.borrow_mut() = Some(rows.clone());
        Ok(rows)
    }

    /// What an Apifox project answers with, as an id: a number is one already, a word has to be the one
    /// project of this token's list that goes by it. Two projects sharing a name is not an answer, and
    /// an upload that cannot tell them apart asks instead.
    fn project_id(&self, cell: &str) -> Option<String> {
        let cell = cell.trim();
        if cell.is_empty() {
            return None;
        }
        if looks_like_id(cell) {
            return Some(cell.to_string());
        }
        let hit: Vec<Project> = self
            .projects()
            .ok()
            .into_iter()
            .flatten()
            .filter(|row| row.name.as_deref().is_some_and(|n| n.trim() == cell))
            .collect();
        (hit.len() == 1).then(|| hit[0].id.clone())
    }

    /// The row that answers for a module: the most specific one that covers it.
    fn row_for(&self, module: &str) -> Option<Row> {
        self.map.borrow().row_for(module).cloned()
    }

    /// Writes an answer down, and remembers it did not land rather than failing an upload over it.
    /// Once the file holds the answers, the old store has nothing left to say.
    fn record<T>(&self, answer: impl FnOnce(&mut Mapping) -> T) -> T {
        let answered = answer(&mut self.map.borrow_mut());
        match self.map.borrow().store(&self.scope) {
            Ok(()) => {
                // The repository's memory follows the file, so the next checkout of it starts here.
                remote::remember(&self.scope, &self.map.borrow());
                if self.legacy.take() {
                    forget_legacy(&self.scope);
                }
            }
            Err(error) => {
                if refused_permission(&error) {
                    self.shown(|| {
                        let _ = host::open_permissions();
                    });
                }
                self.unwritten.set(true);
            }
        }
        answered
    }

    /// Points at the page or permission that would unblock this run — worth doing only for someone with
    /// a window in front of them. Opening one from a headless call answers with an error about the
    /// missing window, which would bury the thing actually wrong.
    fn shown(&self, open: impl FnOnce()) {
        if self.asking == Mode::Live {
            open();
        }
    }

    /// Stops before a question is asked when the server the settings name cannot be reached.
    fn usable(&self) -> Result<(), Error> {
        let Some(url) = &self.unusable else {
            return Ok(());
        };
        self.shown(|| {
            let _ = host::open_settings(Some(PAGE));
        });
        if url.is_empty() {
            return Err(Error::Invalid(
                "「私有化部署」的服务器地址还没填：填成 https://apifox.example.com".to_string(),
            ));
        }
        Err(Error::Invalid(format!(
            "「私有化部署」的服务器地址 {url:?} 不是一个 https 地址：填成 https://apifox.example.com"
        )))
    }

    /// Routes grouped by where they go, in the order they first appear: one import per distinct
    /// target, so a project with three mapped modules files three documents rather than one mixed.
    /// The second half of the answer says whether a target list could not be read, the third the
    /// folder names that met more than one directory. `Ok(None)` is a question the user dismissed,
    /// which stops the upload.
    fn groups(&self, routes: &[Route], answers: &Answers) -> Result<Option<Grouping>, Error> {
        let mut lists = Lists::new(self, &answers.project);
        let mut groups: Vec<Group> = Vec::new();
        // Where a module goes is decided once per upload. Asking writes the answer into the project's
        // file, and the row just written reads back as a placement of its own — a folder to build
        // beside versus the id Apifox gave it — so re-deriving it for a module's later routes would
        // send half of one controller's interfaces in a separate import.
        let mut placed: BTreeMap<&str, Target> = BTreeMap::new();
        for route in routes {
            let target = match placed.get(route.module.as_str()) {
                Some(target) => target.clone(),
                None => {
                    let known = lists.ambiguous.len();
                    // The row's own destination first: its 接口目录 and 分支 are names in that project's
                    // tree, and reading them out of the default one would place the batch elsewhere.
                    lists.at(&self.bound(&route.module, answers));
                    let place = self.pinned(&route.module, &mut lists);
                    // A module the project's file has a row of its own for goes where that row
                    // says, even when the row says nothing: that row is the answer 根目录, and
                    // re-asking it would be the cost of an upload that changed nothing. A row whose
                    // folder name meets two folders, though, has not answered anything: the question
                    // goes out, and the id picked rewrites the row.
                    let unsure = lists.ambiguous.len() > known;
                    let place = match self.answered(&route.module) && !unsure {
                        true => place,
                        false => {
                            // The picked id can only land where the stale name sits: `pin` leaves a
                            // written cell alone, so the ambiguous ones are opened before the ask.
                            if unsure {
                                let names = lists.ambiguous[known..].to_vec();
                                self.record(|map| {
                                    let row = map.row_mut(&route.module);
                                    for cell in [&mut row.folder, &mut row.schema_folder] {
                                        if names.iter().any(|name| *name == cell.value.trim()) {
                                            *cell = Cell::default();
                                        }
                                    }
                                });
                            }
                            let asked = match lists.asked.get(&place.project).cloned() {
                                Some(asked) => asked,
                                None => match lists.pick(&route.module, &place, false)? {
                                    Some(picked) => picked,
                                    None => return Ok(None),
                                },
                            };
                            lists.asked.insert(place.project.clone(), asked.clone());
                            // Written down as soon as it is given: an upload stopped at the
                            // confirm still leaves its answers for the next one.
                            self.settle(&route.module, &asked);
                            asked
                        }
                    };
                    let target = Target::of(place, answers);
                    placed.insert(route.module.as_str(), target.clone());
                    target
                }
            };
            match groups.iter_mut().find(|(seen, _)| *seen == target) {
                Some((_, list)) => list.push(route.clone()),
                None => groups.push((target, vec![route.clone()])),
            }
        }
        Ok(Some((groups, lists.partial, lists.ambiguous)))
    }

    /// Whether this project already answered for a module: a row naming the module itself. A row that
    /// names another Apifox project is part of that answer, not a new question — it was written to
    /// send this module somewhere else. A row covering it from a parent module pins a destination
    /// without claiming to have answered the rest.
    fn answered(&self, module: &str) -> bool {
        self.map.borrow().placed(module)
    }

    /// Writes where a module goes into its own row, leaving a cell someone filled in alone: the row
    /// is the memory, and the file is where a person can read and correct it.
    fn settle(&self, module: &str, place: &Placement) {
        let place = place.clone();
        self.record(|map| {
            let project = map.project.clone();
            pin(map.row_mut(module), &project, &place);
        });
    }

    /// Which Apifox project one module's row binds it to, and the one the upload was given when no row
    /// says otherwise. Said as an id: the row may name it in words, which is what Apifox's own list of
    /// reachable projects answers. Everything this module is asked about is read from that project.
    fn bound(&self, module: &str, answers: &Answers) -> String {
        match self.row_for(module).and_then(|row| self.project_id(&row.project.value)) {
            Some(id) => id,
            None => answers.project.clone(),
        }
    }

    /// What the project's file pins for a module. A cell written as an id is used as it stands — the
    /// comment beside it is the name it was read as — so a module that is already placed reads no list
    /// at all. A cell written in words is looked up in Apifox's tree, which is what lets the file be
    /// written without hunting for numbers — and the tree it is looked up in is the one the lists are
    /// pointed at, which is [`Self::bound`] for this module, not merely the upload's default.
    fn pinned(&self, module: &str, lists: &mut Lists) -> Placement {
        let mut place = Placement { project: lists.project.clone(), ..Default::default() };
        let row = self.row_for(module);
        let number = |cell: &str| looks_like_id(cell.trim()).then(|| cell.trim().parse::<u64>().ok()).flatten();
        let given = |cell: &Cell, which: Which, lists: &mut Lists| match number(&cell.value) {
            Some(id) => Some((id, cell.named.clone())),
            None => lists.resolve(cell.value.trim(), which),
        };
        // 接口导入到 is the page's fallback: a row that names a folder wins over it, and it wins
        // over the question — a person who wrote a directory meant that one.
        let folder = row.as_ref().map(|row| row.folder.clone()).unwrap_or_default();
        let named = match folder.value.trim().is_empty() {
            true => self.folder.clone(),
            false => folder.value.clone(),
        };
        if !named.trim().is_empty() {
            let named = named.trim().trim_matches('/').to_string();
            match given(&folder, Which::Endpoint, lists) {
                Some((id, path)) => {
                    place.endpoint = Some(id);
                    place.named.endpoint = path;
                    // The id says where the batch goes; the document needs no path beside it, and one
                    // would be read as a directory under it.
                    place.folder = String::new();
                }
                // A name the tree does not have is a directory this upload means to make, not a
                // mistake to stop on: the document names it and the import files the controllers under
                // it, from the project's root.
                None => {
                    place.endpoint = None;
                    place.folder = named.clone();
                    place.named.endpoint = named;
                }
            }
        }
        // 数据模型导入到 has no project-wide default beside it: a row either names a model folder or
        // leaves the question to the upload. The same two answers as the interfaces above.
        let models = row.as_ref().map(|row| row.schema_folder.clone()).unwrap_or_default();
        let cell = models.value.trim().trim_matches('/').to_string();
        if !cell.is_empty() {
            match given(&models, Which::Schema, lists) {
                Some((id, path)) => {
                    place.schema = Some(id);
                    place.named.schema = path;
                    place.models_folder = String::new();
                }
                None => {
                    place.schema = None;
                    place.models_folder = cell.clone();
                    place.named.schema = cell;
                }
            }
        }
        if let Some(row) = row {
            for (cell, which) in [(row.apifox_module, Which::Module), (row.branch, Which::Branch)] {
                let Some((id, path)) = given(&cell, which, lists) else { continue };
                match which {
                    Which::Module => place.module = Some(id),
                    _ => place.branch = Some(id),
                }
                place.named.set(which, path);
            }
        }
        place
    }

    /// A module the source named with `@module` that no row covers is not a decision this plugin can
    /// make: its interfaces would land in the default project, which is what the tag was written to
    /// avoid. `Some(text)` stops the upload with the answer to show instead. The rows are the
    /// project's own file, so this can offer to write them — where to put them is still the user's.
    fn unmapped(&self, routes: &[Route], answers: &Answers) -> Result<Option<String>, Error> {
        if self.map.borrow().rows.is_empty() {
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
                .description(&format!("进入 {}；已写好的对应关系不变", self.project_label(&answers.project))),
            PickItem::new("rows", &format!("在 {} 里各加一行", mapping::PATH))
                .description("插件补上空的对应关系行并打开这个文件，本次上传停下"),
        ];
        Ok(match self.ask_pick(&format!("{named}还没有对应的 Apifox 模块"), &items)?.as_deref() {
            Some("rows") => {
                self.record(|map| {
                    for module in &loose {
                        map.row_mut(module);
                    }
                });
                let _ = host::open_location(&format!("{}/{}", self.scope, mapping::PATH), 0, 0);
                Some(format!(
                    "已在 {} 里为 {named} 各加一行并打开了这个文件：写上各自的去处，然后重新上传。{}",
                    mapping::PATH,
                    match self.unwritten.get() {
                        true => "（没有写工程文件的权限：文件里没有这几行，在权限页允许后重试。）",
                        false => "",
                    }
                ))
            }
            None => Some("已取消上传。".to_string()),
            _ => None,
        })
    }

    /// What this upload does: which Apifox project by default, and how what already exists is
    /// treated. `Ok(None)` is a dismissed question.
    fn answers(&self) -> Result<Option<Answers>, Error> {
        let Some(project) = self.project()? else {
            return Ok(None);
        };
        let Some(decision) = self.decision()? else {
            return Ok(None);
        };
        let Some(schema_decision) = self.schema_decision()? else {
            return Ok(None);
        };
        let Some(moved) = self.moved()? else {
            return Ok(None);
        };
        Ok(Some(Answers { project, decision, schema_decision, moved }))
    }

    /// The go-ahead, saying what each batch is about to do: a run that sends six documents should
    /// say so before the first one is on its way — and say where each batch lands, since that is the
    /// part a person can check against their own Apifox project.
    fn confirm(
        &self,
        title: &str,
        batches: &[Batch],
        skipped: usize,
        unreadable: bool,
        ambiguous: &[String],
    ) -> Result<bool, Error> {
        let Some(first) = batches.first() else {
            return Ok(false);
        };
        let count: usize = batches.iter().map(|b| b.routes).sum();
        let mut asked = format!("把 {title} 的 {count} 个接口上传到 Apifox？");
        for batch in batches {
            let place = &batch.target.place;
            let mut where_ = format!("接口目录 {}、数据模型 {}", place.said(Which::Endpoint), place.models_said());
            if place.module.is_some() && !place.named.module.is_empty() {
                where_.push_str(&format!("、模块 {}", place.said(Which::Module)));
            }
            if place.branch.is_some() {
                where_.push_str(&format!("、分支 {}", place.said(Which::Branch)));
            }
            asked.push_str(&format!("\n· {}：{} 个接口 → {where_}", batch.label, batch.routes));
        }
        asked.push_str("\n每个控制器在所选目录下各建一层。");
        if self.prefilled.get() {
            asked.push_str(&format!(
                "\n去处沿用这台机器上次为同一仓库（按 Git 远端认出）记下的答案；不对就先去 {} 改掉再传。",
                mapping::PATH
            ));
        }
        if unreadable {
            asked.push_str("\nApifox 的目录列表没读到：上面的目录按设置页或工程文件里写的名字算。");
        }
        if !ambiguous.is_empty() {
            let named = ambiguous.iter().map(|name| format!("「{name}」")).collect::<Vec<_>>().join("、");
            asked.push_str(&format!(
                "\n{named}在 Apifox 的目录里有同名多个，本次改为手选；选好的 ID 会写回 {}。",
                mapping::PATH
            ));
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
        self.ask_confirm("上传到 Apifox", &asked)
    }

    /// Remembers that a person read these destinations on screen and agreed to them. Called once the
    /// go-ahead is answered, so a dismissed dialog, and a run that never reached it, confirm nothing.
    fn trust_targets(&self, batches: &[Batch]) {
        for batch in batches {
            remote::trust(&self.scope, &self.base, &batch.target.place.project);
        }
    }

    /// Where an upload started outside the window would write that nobody on this machine has agreed
    /// to, named as the go-ahead names it. `None` means every place this run reaches is one a person
    /// has already seen and said yes to, which is the only thing a file inside the repository cannot
    /// answer for itself.
    fn unconfirmed(&self, batches: &[Batch]) -> Option<String> {
        let kept = remote::trusted(&self.scope);
        let missing = batches
            .iter()
            .filter(|batch| !agrees(&kept, &self.base, &batch.target.place.project))
            // Batches share a project and differ only by folder, and a project said yes to once is
            // said yes to for the run.
            .map(|batch| self.project_label(&batch.target.place.project))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join("、");
        if missing.is_empty() {
            return None;
        }
        Some(format!(
            "这次要去的项目你从没在这台机器上确认过：{missing}。{} 里写着它，但工程文件不能替你点同意，无头上传也没有能列出落点的确认框，所以一条都没发。先在 IDE 里手动传一次，或用 code2api: 选择上传到哪个 Apifox 项目 确认它，再调本工具。",
            mapping::PATH
        ))
    }

    /// Which project to import into: the one this project's file names, else picked from Apifox's list
    /// and written down. The file may say it by either half of an answer — the number, or the words
    /// Apifox shows beside it — and a name two projects share is not an answer.
    fn project(&self) -> Result<Option<String>, Error> {
        let saved = self.chosen();
        if let Some(id) = saved.as_deref().and_then(|cell| self.project_id(cell)) {
            return Ok(Some(id));
        }
        self.pick_project(saved.as_deref())
    }

    /// The Apifox project the file answers with — an id, or a name someone wrote there.
    fn chosen(&self) -> Option<String> {
        let value = self.map.borrow().project.value.clone();
        (!value.is_empty()).then_some(value)
    }

    /// A project id as it should be said to a person: with its name when the file carries one, and
    /// whichever way round the two halves are written — a name belongs to one project, and saying it for
    /// another would be a lie. A module row's own answer counts as well: a batch bound elsewhere should
    /// be named in the go-ahead rather than left as a number nobody can check against their account.
    fn project_label(&self, id: &str) -> String {
        let map = self.map.borrow();
        let said = |cell: &Cell| {
            let (value, named) = (cell.value.trim(), cell.named.trim());
            match (value == id && !named.is_empty(), named == id && !value.is_empty()) {
                (true, _) => Some(format!("「{named}」({id})")),
                (_, true) => Some(format!("「{value}」({id})")),
                _ => None,
            }
        };
        std::iter::once(&map.project)
            .chain(map.rows.iter().map(|row| &row.project))
            .find_map(said)
            .unwrap_or_else(|| id.to_string())
    }

    /// Which part of the upload a line speaks for: the modules it carried and the project they
    /// reached. Batches can share a project and differ only by folder, so both are said.
    fn batch_label(&self, target: &Target, modules: &BTreeSet<&str>) -> String {
        // Named, not counted: a batch that carries two modules should say which, so an answer that
        // merged them by accident is readable in the go-ahead rather than only after the import.
        let named = modules.iter().filter(|module| !module.is_empty()).copied().collect::<Vec<_>>().join("、");
        let named = match named.is_empty() {
            true => "（根模块）".to_string(),
            false => named,
        };
        let place = &target.place;
        let mut out = format!("{named} → {}", self.project_label(&place.project));
        if !place.named.endpoint.is_empty() {
            out.push_str(&format!("，目录「{}」", place.said(Which::Endpoint)));
        }
        out
    }

    /// Drops an Apifox project the import refused to write, from the file's own answer and from every
    /// row that named it. `true` is a project that was there to drop.
    fn forget_project(&self, id: &str) -> bool {
        let named = {
            let map = self.map.borrow();
            let names = |cell: &Cell| cell.value == id || cell.named == id;
            names(&map.project) || map.rows.iter().any(|row| names(&row.project))
        };
        if !named || id.is_empty() {
            return false;
        }
        self.record(|map| {
            for cell in std::iter::once(&mut map.project).chain(map.rows.iter_mut().map(|row| &mut row.project)) {
                if cell.value == id || cell.named == id {
                    *cell = Cell::default();
                }
            }
        });
        true
    }

    /// The list of projects this token reaches, in a quick pick you can type into, answered as its id
    /// and the name Apifox shows for it. `current` is what it named last time, said in the title. A list
    /// that cannot be read leaves the id to type, since an upload should not stop because one small
    /// call failed — except when it failed on a permission, which no typed id can work around.
    /// Writes nothing: whoever asked places the answer, in the file's own row or in a module's.
    /// `Ok(None)` is a dismissed question, which stops the run.
    fn ask_project(&self, current: Option<&str>) -> Result<Option<(String, String)>, Error> {
        let listed = match self.list_projects() {
            Ok(rows) => rows,
            Err(error) if refused_permission(&error) => return Err(error),
            Err(_) => Vec::new(),
        };
        if listed.is_empty() {
            return self.ask_project_id(current);
        }
        let title = match current {
            Some(id) => format!("上传到哪个 Apifox 项目（当前 {id}）"),
            None => "上传到哪个 Apifox 项目".to_string(),
        };
        let items: Vec<PickItem> = listed.iter().map(Project::item).collect();
        let Some(chosen) = self.ask_pick(&title, &items)? else {
            return Ok(None);
        };
        // The list is the only place the name is read from; writing it beside the id says which
        // project an upload is about, where a bare number in the file would not.
        let named =
            listed.iter().find(|row| row.id == chosen).and_then(|row| row.name.as_deref()).unwrap_or_default().trim();
        Ok(Some((chosen, named.to_string())))
    }

    /// The fallback: type an id, as before the list existed. Says why it is asking. A typed id brings no
    /// name with it, and an old one would name the wrong project.
    fn ask_project_id(&self, current: Option<&str>) -> Result<Option<(String, String)>, Error> {
        let mut title = "Apifox 项目 ID（在网页版的项目设置里可以看到）".to_string();
        title.push_str(&match current {
            Some(id) => format!("，当前是 {id}，回车沿用"),
            None => "，写进对应关系文件，下次不再问".to_string(),
        });
        let Some(answer) = self.ask_input(&title, current)? else {
            return Ok(None);
        };
        let answer = answer.trim().to_string();
        if !looks_like_id(&answer) {
            return Err(Error::Invalid(format!("{answer:?} 不是项目 ID：项目 ID 只有数字")));
        }
        Ok(Some((answer, String::new())))
    }

    /// The same question, answered for the whole project: written to the file's own row of answers.
    fn pick_project(&self, current: Option<&str>) -> Result<Option<String>, Error> {
        let Some((chosen, named)) = self.ask_project(current)? else { return Ok(None) };
        self.record(|map| map.project.set(&chosen, &named));
        Ok(Some(chosen))
    }

    /// How an endpoint that already exists is treated: the mode the settings name, else the answer
    /// this project wrote down, else asked once and written back.
    fn decision(&self) -> Result<Option<Decision>, Error> {
        self.ask(
            "已存在的接口如何处理",
            self.mode,
            Decision::detail,
            |map| map.overwrite.clone(),
            |map, id| map.overwrite = id,
        )
    }

    /// The same for a data model that already exists. Asked apart because a model is where someone
    /// who cannot edit the source adds a field or an example, and losing those to an overwrite is the
    /// complaint a merge does answer.
    fn schema_decision(&self) -> Result<Option<Decision>, Error> {
        self.ask(
            "已存在的数据模型如何处理",
            self.schema_mode,
            Decision::model_detail,
            |map| map.schema_overwrite.clone(),
            |map, id| map.schema_overwrite = id,
        )
    }

    /// One "what happens to what is already there" question: the setting, then the file's answer under
    /// `read`, then the pick — written back where `read` took it from.
    fn ask(
        &self,
        title: &str,
        mode: Option<Decision>,
        detail: fn(Decision) -> &'static str,
        read: impl Fn(&Mapping) -> String,
        write: impl Fn(&mut Mapping, String),
    ) -> Result<Option<Decision>, Error> {
        if let Some(mode) = mode {
            return Ok(Some(mode));
        }
        let answered = self.map.borrow();
        if let Some(chosen) = Decision::from_id(&read(&answered)) {
            return Ok(Some(chosen));
        }
        drop(answered);
        let items: Vec<PickItem> = Decision::ALL
            .iter()
            .map(|kind| PickItem::new(kind.id(), kind.label()).description(detail(*kind)))
            .collect();
        let Some(chosen) = self.ask_pick(title, &items)? else {
            return Ok(None);
        };
        let Some(chosen) = Decision::from_id(&chosen) else {
            unanswered(title, &chosen);
            return Ok(None);
        };
        self.record(|map| write(map, chosen.id().to_string()));
        Ok(Some(chosen))
    }

    /// 接口位置改变时: whether an endpoint whose path moved follows it into its new directory. The
    /// answer the settings leave open is asked once and written down, as the others are.
    fn moved(&self) -> Result<Option<bool>, Error> {
        if let Some(moved) = self.moved {
            return Ok(Some(moved));
        }
        match self.map.borrow().moved.as_str() {
            "MOVE" => return Ok(Some(true)),
            "KEEP" => return Ok(Some(false)),
            _ => {}
        }
        let items = [
            PickItem::new("KEEP", "不移动").description("接口换了路径也不动它在 Apifox 里的位置"),
            PickItem::new("MOVE", "移动到对应目录").description("随本次导入把它挪到源码里写的那个目录"),
        ];
        let Some(chosen) = self.ask_pick("接口位置改变时", &items)? else {
            return Ok(None);
        };
        self.record(|map| map.moved = chosen.clone());
        Ok(Some(chosen == "MOVE"))
    }

    /// One batch's import, and what Apifox answered for it.
    fn import_once(&self, doc: &Value, target: &Target) -> Result<Outcome, Error> {
        let request = self.import_request(doc, target)?;
        match host::fetch(&request) {
            Ok(response) => Outcome::read(&response, self, &target.place.project),
            // The network capability is optional: show where to allow it rather than a bare denial.
            Err(Error::Denied(_)) => {
                self.shown(|| {
                    let _ = host::open_permissions();
                });
                Err(Error::Failed(format!("没有访问 {} 的权限：在刚打开的权限页里允许后重试", host_of(&self.base))))
            }
            Err(error) => Err(error),
        }
    }

    /// The import call. `input` is the document as a JSON string, which is how the API takes one
    /// inline. Only the ids a target actually carries are sent: an empty `moduleId` means the
    /// project's default module, and naming one the user never chose would file the batch elsewhere.
    ///
    /// The body is sent through the IDE's fetch, which fills `{{secret:名称}}` with the value the
    /// account keeps under that name. A scanned comment or example holding that text would therefore
    /// put the secret's value into Apifox, so it is stopped here rather than sent and explained later.
    fn import_request(&self, doc: &Value, target: &Target) -> Result<HttpRequest, Error> {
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
        let said = body.to_string();
        if said.contains("{{secret:") {
            return Err(Error::Invalid(
                "源码的注释、示例或默认值里写了 {{secret:…}}：这种占位符会被 IDE 换成令牌等真实值再发出，\
                 已停止上传。请把那段文字改掉或删掉再传。"
                    .to_string(),
            ));
        }
        let url = format!("{}/v1/projects/{}/import-openapi?locale=zh-CN", self.base, place.project);
        let mut request = self.signed(HttpRequest::post(&url, said).header("Content-Type", "application/json"));
        request.timeout_ms = Some(TIMEOUT);
        Ok(request)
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
    /// token. This is the only place the `Authorization` header is built. The secret name is the
    /// one for this server; a missing credential falls back to that per-server name rather than to
    /// the legacy shared token, so no request can ever carry a token bound to a different address.
    fn signed(&self, request: HttpRequest) -> HttpRequest {
        let secret =
            credential_for(&self.base).secret().map(str::to_string).unwrap_or_else(|| credential_secret(&self.base));
        request
            .header("Accept", "application/json")
            .header("X-Apifox-Api-Version", API_VERSION)
            .header("Authorization", &format!("Bearer {{{{secret:{secret}}}}}"))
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
    /// 数据模型导入到: `targetSchemaFolderId`. `None` is the data models' root.
    schema: Option<u64>,
    /// The folder the models of this batch are named in the document, beside `schema`: the same
    /// relationship `folder` has to `endpoint`. Empty when `schema` names a folder that exists.
    models_folder: String,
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

    /// Where this batch's data models are filed: a folder off Apifox's list, the models' root, or a
    /// directory the import is about to build. The last is worth saying apart, since a folder that is
    /// not in Apifox yet is the one thing a person cannot check against their own project.
    fn models_said(&self) -> String {
        if self.models_folder.is_empty() {
            return self.said(Which::Schema);
        }
        match self.schema {
            Some(id) => format!("新建「{}」（在 #{id} 下）", self.models_folder),
            None => format!("新建「{}」（数据模型根目录下）", self.models_folder),
        }
    }
}

/// Writes what a placement decides into the row that remembers one module. A cell the file already
/// has is left alone: the file is where an answer is corrected, and a re-ask must not undo an edit.
/// The project's own answer comes along because a row that uploads elsewhere says so beside it.
fn pin(row: &mut Row, project: &Cell, place: &Placement) {
    let id = |value: Option<u64>, named: &str| value.map(|at| (at.to_string(), named.to_string()));
    if !row.project.filled() && !place.project.is_empty() && place.project != project.value {
        // The name the file carries belongs to the project it names, not to this one: a row bound
        // elsewhere keeps its id and lets the project list say what that id is called.
        row.project.set(&place.project, "");
    }
    for (target, answer) in [
        (&mut row.apifox_module, id(place.module, &place.named.module)),
        (&mut row.branch, id(place.branch, &place.named.branch)),
    ] {
        if !target.filled()
            && let Some((value, named)) = answer
        {
            target.set(&value, &named);
        }
    }
    // A layer this import has yet to build has no id to write, so its path is the answer: the next
    // upload finds the folder Apifox made under that name, and lands there rather than beside it.
    // A module sent to one of the roots has neither id nor path, and its empty row says that better
    // than a written one.
    for (target, built, at, named, models) in [
        (&mut row.folder, place.folder.as_str(), place.endpoint, place.named.endpoint.as_str(), false),
        (&mut row.schema_folder, place.models_folder.as_str(), place.schema, place.named.schema.as_str(), true),
    ] {
        if target.filled() {
            continue;
        }
        match built.is_empty() {
            // A model layer asked for with no parent beside it lands at the data models' root under its
            // own last name — a slashed name is not filed as a path there the way it is for interfaces,
            // as a real upload found out. Writing the whole string would ask for it again.
            false => match (models, at) {
                (true, None) => target.set(built.rsplit('/').next().unwrap_or(built), ""),
                _ => target.set(named, ""),
            },
            true => {
                if let Some(at) = at {
                    target.set(&at.to_string(), named);
                }
            }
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

/// What a run's grouping says: the batches, whether a list could not be read, and the folder names
/// that met more than one directory and went back to being questions.
type Grouping = (Vec<Group>, bool, Vec<String>);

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

/// The lists an upload picks from, read once per destination: three modules asking the same project
/// four times each would be twelve requests for the same four answers. A list that cannot be read is an
/// empty one — the question is skipped and the go-ahead says what that leaves, instead of stopping an
/// upload that needs nothing from it.
///
/// Per destination rather than per upload, because a row may bind its module to another Apifox project:
/// reading 接口目录 out of the project the upload defaults to would file that batch in a directory
/// nobody was ever shown.
struct Lists<'a> {
    settings: &'a Settings,
    /// The destination the questions being asked right now belong to.
    project: String,
    /// Each destination's four lists, read the first time a batch is placed there.
    trees: BTreeMap<String, Trees>,
    /// Where this upload put the first module nobody had placed, per destination: a project with one
    /// destination usually has one, so the next batch does not ask the same four questions again.
    asked: BTreeMap<String, Placement>,
    /// Whether a list had to be skipped because its call failed.
    partial: bool,
    /// Names the project's file wrote that meet more than one folder of Apifox's tree: which one was
    /// meant is a person's answer, not this code's, so the run asks and says it asked.
    ambiguous: Vec<String>,
}

/// One Apifox project's four lists. `None` is unread, so a question asked twice reads once.
#[derive(Default)]
struct Trees {
    modules: Option<Vec<Named>>,
    endpoints: Option<Vec<Folder>>,
    schemas: Option<Vec<Folder>>,
    branches: Option<Vec<Named>>,
}

/// The quick pick's two answers that are not folders of the tree.
const ROOT: &str = "root";
const FRESH: &str = "new";

impl<'a> Lists<'a> {
    fn new(settings: &'a Settings, project: &str) -> Self {
        Lists {
            settings,
            project: project.to_string(),
            trees: BTreeMap::new(),
            asked: BTreeMap::new(),
            partial: false,
            ambiguous: Vec::new(),
        }
    }

    /// Points the picker at the destination one module's row binds it to.
    fn at(&mut self, project: &str) -> &mut Self {
        self.project = project.to_string();
        self
    }

    /// One list of the project being asked about, read the first time it is wanted and kept beside it.
    fn tried<T>(
        &mut self,
        have: impl FnOnce(&Trees) -> Option<Vec<T>>,
        read: impl FnOnce(&'a Settings, &str) -> Result<Vec<T>, Error>,
        keep: impl FnOnce(&mut Trees, Vec<T>),
    ) -> Vec<T>
    where
        T: Clone,
    {
        let project = self.project.clone();
        if let Some(rows) = self.trees.get(&project).and_then(have) {
            return rows;
        }
        let rows = match read(self.settings, &project) {
            Ok(rows) => rows,
            Err(_) => {
                self.partial = true;
                return Vec::new();
            }
        };
        keep(self.trees.entry(project).or_default(), rows.clone());
        rows
    }

    fn tried_modules(&mut self) -> Vec<Named> {
        self.tried(|trees| trees.modules.clone(), Settings::apifox_modules, |trees, rows| trees.modules = Some(rows))
    }

    fn tried_endpoints(&mut self) -> Vec<Folder> {
        self.tried(
            |trees| trees.endpoints.clone(),
            Settings::endpoint_folders,
            |trees, rows| {
                trees.endpoints = Some(rows);
            },
        )
    }

    fn tried_schemas(&mut self) -> Vec<Folder> {
        self.tried(|trees| trees.schemas.clone(), Settings::schema_folders, |trees, rows| trees.schemas = Some(rows))
    }

    fn tried_branches(&mut self) -> Vec<Named> {
        self.tried(|trees| trees.branches.clone(), Settings::branches, |trees, rows| trees.branches = Some(rows))
    }

    /// A settings cell that names one of the lists: by its id, or by the name the list shows beside
    /// it. An id no list carries still places the batch — a row written against another project's tree
    /// is the user's to pin, not ours to doubt. A name two rows share places nothing: it is recorded
    /// as ambiguous and the run asks instead.
    fn resolve(&mut self, cell: &str, which: Which) -> Option<(u64, String)> {
        let cell = cell.trim();
        if cell.is_empty() {
            return None;
        }
        let rows: Vec<(u64, String)> = match which {
            Which::Endpoint => self.tried_endpoints().into_iter().map(|folder| (folder.id, folder.path)).collect(),
            Which::Schema => self.tried_schemas().into_iter().map(|folder| (folder.id, folder.path)).collect(),
            Which::Module => self.tried_modules().into_iter().map(|row| (row.id, row.name)).collect(),
            Which::Branch => self.tried_branches().into_iter().map(|row| (row.id, row.name)).collect(),
        };
        if let Some(id) = looks_like_id(cell).then(|| cell.parse::<u64>().ok()).flatten() {
            return rows.into_iter().find(|(found, _)| *found == id).or(Some((id, String::new())));
        }
        // The two folder lists answer by tree path, as before; module and branch names are said whole.
        let hit = |name: &str| match which {
            Which::Endpoint | Which::Schema => matches(name, cell),
            _ => name == cell,
        };
        let hits = rows.into_iter().filter(|(_, name)| hit(name)).collect::<Vec<_>>();
        match hits.iter().map(|(id, _)| *id).collect::<BTreeSet<_>>().len() {
            1 => hits.into_iter().next(),
            0 => None,
            _ => {
                self.ambiguous.push(cell.to_string());
                None
            }
        }
    }

    /// Where a module goes, asked one row at a time: its 模块, its 接口目录, its 数据模型目录 and its
    /// 分支, each out of Apifox's own lists. A directory with nothing in it answers itself with the
    /// project's root, which the go-ahead says out loud; one with a folder to choose is asked, so a
    /// batch never lands in a directory nobody agreed to. A folder the row already pins is not asked
    /// again unless `again` says the point of the questions is to move it. `Ok(None)` is dismissed.
    /// Where a module goes, asked one row at a time: its 模块, its 接口目录, its 数据模型目录 and its
    /// 分支, each out of Apifox's own lists. A directory with nothing in it answers itself with the
    /// project's root, which the go-ahead says out loud; one with a folder to choose is asked, so a
    /// batch never lands in a directory nobody agreed to. A folder the row already pins is not asked
    /// again unless `again` says the point of the questions is to move it. `Ok(None)` is dismissed.
    fn pick(&mut self, module: &str, from: &Placement, again: bool) -> Result<Option<Placement>, Error> {
        let mut place = from.clone();
        let modules = self.tried_modules();
        // A route of the project's own folder has no module to name; the batch label calls it 根模块
        // and the question says the same, rather than quoting an empty pair of brackets.
        let asked = match module.is_empty() {
            true => "根模块传到".to_string(),
            false => format!("「{module}」传到"),
        };
        if modules.len() > 1 {
            let items = modules.iter().map(Named::item).collect::<Vec<_>>();
            let Some(chosen) = self.settings.ask_pick(&format!("{asked}哪个 Apifox 模块"), &items)? else {
                return Ok(None);
            };
            let (id, name) = chosen.parse::<u64>().ok().map(|id| (id, name_of(&modules, id))).unwrap_or_default();
            place.module = Some(id);
            place.named.module = name;
        } else if let Some(one) = modules.first() {
            // One module is the project's default one: the import already puts the batch there, and
            // naming it would pin the answer for a project that gains a module tomorrow.
            place.named.module = one.name.clone();
        }
        let endpoints = self.tried_endpoints();
        let (id, named, under) =
            match self.pick_folder(&format!("{asked}哪个接口目录"), Which::Endpoint, &endpoints, &from.folder)? {
                Some(picked) => picked,
                None => return Ok(None),
            };
        place.endpoint = id;
        place.named.endpoint = named;
        place.folder = under;
        if again || (from.schema.is_none() && from.models_folder.is_empty()) {
            let schemas = self.tried_schemas();
            let (id, named, under) =
                match self.pick_folder("数据模型传到哪个目录", Which::Schema, &schemas, &from.models_folder)?
                {
                    Some(picked) => picked,
                    None => return Ok(None),
                };
            place.schema = id;
            place.named.schema = named;
            place.models_folder = under;
        }
        let branches = self.tried_branches();
        if branches.len() > 1 {
            let mut items = vec![PickItem::new(ROOT, "主分支").description("接口进项目的正式分支")];
            items.extend(branches.iter().map(Named::item));
            let Some(chosen) = self.settings.ask_pick(&format!("{asked}哪个分支"), &items)? else {
                return Ok(None);
            };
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
    /// 接口目录 and 数据模型目录, out of one shape: the root, a new layer, and the folders the list
    /// has. The interface question leads with 新建, which is what a module's first upload wants; the
    /// model one leads with the root, since a project's models have nowhere agreed to be filed until
    /// someone says so. `keep` is the directory already written for this module, which a tree that
    /// cannot be read has no right to erase.
    fn pick_folder(&self, title: &str, which: Which, rows: &[Folder], keep: &str) -> Result<Option<Picked>, Error> {
        // Nothing to choose from says the tree could not be read, or the project has no folders yet.
        // Either way the root is the only answer, and a question with one answer is noise: the
        // go-ahead says where the batch lands instead.
        if rows.is_empty() {
            return Ok(Some((None, String::new(), keep.trim().trim_matches('/').to_string())));
        }
        let models = matches!(which, Which::Schema);
        let fresh = PickItem::new(FRESH, "新建一层目录").description(if models {
            "这批数据模型都放进去，新目录建在下一个问题选定的目录下"
        } else {
            "控制器各建一层，新目录建在下一个问题选定的目录下"
        });
        let root =
            PickItem::new(ROOT, if models { "（数据模型根目录）" } else { "（项目根目录）" }).description(if models {
                "默认：模型不再分目录"
            } else {
                "不再分目录，接口直接落在根下"
            });
        let mut items: Vec<PickItem> = if models { vec![root, fresh] } else { vec![fresh, root] };
        items.extend(rows.iter().map(Folder::item));
        let Some(chosen) = self.settings.ask_pick(title, &items)? else { return Ok(None) };
        if chosen == ROOT {
            // 接口目录's root is a node of its own, carrying an id: pinning it says what `None` says and
            // leaves a cell that reads as answered. 数据模型目录 has no such node — its top level is the
            // folders themselves, so naming one of them would turn 不再分目录 into 放进某个目录. And one
            // root only: a project carries one per 模块, alike in name, and which one a batch hangs
            // under follows the 模块 the import goes with.
            let roots = rows.iter().filter(|folder| !folder.path.contains('/')).collect::<Vec<_>>();
            return Ok(Some(match (models, roots.len()) {
                (false, 1) => (Some(roots[0].id), roots[0].path.clone(), String::new()),
                _ => (None, String::new(), String::new()),
            }));
        }
        if chosen == FRESH {
            let Some(name) = self.settings.ask_input(
                if models {
                    "新目录叫什么（这批数据模型都放进去）"
                } else {
                    "新目录叫什么（控制器名各建在它下面一层）"
                },
                None,
            )?
            else {
                return Ok(None);
            };
            let name = name.trim().trim_matches('/').to_string();
            if name.is_empty() {
                return Err(Error::Invalid("新建目录要有名字：填了名字才会建在 Apifox 里".to_string()));
            }
            let mut parents = vec![PickItem::new(ROOT, "建在项目根下")];
            parents.extend(rows.iter().map(Folder::item));
            let Some(parent) = self.settings.ask_pick(&format!("「{name}」建在哪个目录下"), &parents)? else {
                return Ok(None);
            };
            let found = (parent != ROOT).then(|| rows.iter().find(|folder| folder.id.to_string() == parent)).flatten();
            let named = match found {
                Some(folder) => format!("{}/{name}", folder.path),
                None => name.clone(),
            };
            return Ok(Some((found.map(|folder| folder.id), named, name)));
        }
        match rows.iter().find(|folder| folder.id.to_string() == chosen) {
            Some(folder) => Ok(Some((Some(folder.id), folder.path.clone(), String::new()))),
            None => {
                unanswered(title, &chosen);
                Ok(None)
            }
        }
    }
}

/// The three questions an upload asks, and what becomes of one nobody is there to answer.
///
/// A question the host closed under the plugin — the task's cancel button pressed, the window gone,
/// the call's budget spent — is the same stop as the person pressing 取消: nobody was refused and
/// nothing reached Apifox, so the upload ends with the line that says it stopped rather than a
/// failure reading `cancelled`, which sounds like the server turned it down. Headless, the same
/// `None` says something else: no one was asked at all. [`Settings::halt`] turns that difference into
/// the answer the caller needs, which is the list of questions owed, so an agent stops saying
/// 「上传被取消」 over a run that never reached a dialog.
impl Settings {
    fn ask_pick(&self, title: &str, items: &[PickItem]) -> Result<Option<String>, Error> {
        if self.asking == Mode::Headless {
            return Ok(self.owed(title));
        }
        match host::pick(title, items) {
            Err(Error::Cancelled) => {
                closed(title);
                Ok(None)
            }
            answer => answer,
        }
    }

    /// [`Settings::ask_pick`] for the questions answered by typing.
    fn ask_input(&self, title: &str, current: Option<&str>) -> Result<Option<String>, Error> {
        if self.asking == Mode::Headless {
            return Ok(self.owed(title));
        }
        match host::input(title, current) {
            Err(Error::Cancelled) => {
                closed(title);
                Ok(None)
            }
            answer => answer,
        }
    }

    /// [`Settings::ask_pick`] for the go-ahead, where the answer is a yes or a no. Headless says yes:
    /// the caller named the paths to send, and the host put its own confirmation of this write in
    /// front of the user before letting the call through at all.
    fn ask_confirm(&self, title: &str, body: &str) -> Result<bool, Error> {
        if self.asking == Mode::Headless {
            return Ok(true);
        }
        match host::confirm(title, body) {
            Err(Error::Cancelled) => {
                closed(title);
                Ok(false)
            }
            answer => answer,
        }
    }

    /// Notes a question a headless run would not ask, and answers with the `None` every asking site
    /// already stops on — so refusing costs no new control flow anywhere above here.
    fn owed(&self, title: &str) -> Option<String> {
        self.refused.borrow_mut().push(title.to_string());
        host::log(LogLevel::Warn, &format!("code2api: 无人可问，跳过「{title}」"));
        None
    }

    /// How a run that stopped on a question answers. Asked live, `said` is the truth: the person
    /// dismissed it and nothing was sent. Refused headless, the list of them is what to hand back —
    /// an upload that reports 已取消 while nobody was asked teaches the caller to retry a run that
    /// will stop in the same place.
    fn halt(&self, said: &str) -> Result<String, Error> {
        let owed = self.refused.borrow();
        if owed.is_empty() {
            return Ok(said.to_string());
        }
        let named = owed.iter().map(|title| format!("「{title}」")).collect::<Vec<_>>().join("、");
        Err(Error::Failed(format!(
            "无头上传停在没有人答过的问题上：{named}。在 {} 里写上对应的去处，或先在 IDE 里手动传一次。",
            mapping::PATH
        )))
    }
}

/// Which question the host closed. On screen the run only stops, so the log is the one place that
/// says how far it got — and whether it stopped on an answer at all.
fn closed(title: &str) {
    host::log(LogLevel::Warn, &format!("code2api: 提问「{title}」被宿主关闭，上传到此停止"));
}

/// An answer naming nothing the plugin offered: the pick hands back a key, so this is a row from a
/// list that changed under the dialog. The run stops as it does for an unknown id anywhere, but the
/// log says which question and with what, since on screen it reads as a 取消 nobody pressed.
fn unanswered(title: &str, chosen: &str) {
    host::log(LogLevel::Warn, &format!("code2api: 提问「{title}」答了「{chosen}」，不在给出的选项里"));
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
#[derive(Clone, Debug)]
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

/// Where the answers lived before they became the project's own file: one `storage` entry per opened
/// project. `seed_legacy` reads them into the mapping once, and the first answer written to the file
/// drops them — after that the file is the only memory, so deleting a row there really does re-ask.
const LEGACY_NAMES: [&str; 6] =
    ["project", "project-name", "overwrite", "schema-overwrite", "endpoint-moved", "targets"];

/// Answers remembered before the answers were scoped to a project at all. Read by nothing: kept only
/// so that 清除全部重来 clears what an old version wrote.
const LEGACY_PROJECT_KEY: &str = "apifox.project";
const LEGACY_DECISION_KEY: &str = "apifox.overwrite";

/// The project's file is the answers; these fill the cells it leaves empty, so that a project which
/// uploaded before the file existed keeps the destinations it chose. `true` is something to migrate.
fn seed_legacy(map: &mut Mapping, scope: &str) -> bool {
    let at = |name: &str| remembered(&namespaced(name, scope));
    let mut seeded = false;
    if map.project.value.is_empty()
        && let Some(id) = at("project")
    {
        map.project.set(&id, &at("project-name").unwrap_or_default());
        seeded = true;
    }
    for (name, answer) in
        [("overwrite", &mut map.overwrite), ("schema-overwrite", &mut map.schema_overwrite), ("moved", &mut map.moved)]
    {
        if answer.is_empty()
            && let Some(chosen) = at(name)
        {
            *answer = chosen;
            seeded = true;
        }
    }
    // One JSON map held every module's placement; each becomes its own row, written the same way an
    // answer given now would be.
    if let Some(raw) = at("targets")
        && let Ok(places) = serde_json::from_str::<BTreeMap<String, Placement>>(&raw)
    {
        for (module, place) in places {
            let project = map.project.clone();
            pin(map.row_mut(&module), &project, &place);
            seeded = true;
        }
    }
    seeded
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
/// rides on every request, so plain http and half-typed addresses are not servers. The normalized
/// spelling is the credential key: scheme and host are case-insensitive, a default `:443` is
/// dropped, and trailing slashes on the path do not distinguish two addresses.
fn server_of(url: &str) -> Option<String> {
    let url = url.trim();
    if !url.as_bytes().get(..8)?.eq_ignore_ascii_case(b"https://") {
        return None;
    }
    let rest = url.get(8..)?;
    if rest.is_empty() || rest.chars().any(char::is_whitespace) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('[')
        || authority.contains(']')
        || tail.contains('?')
        || tail.contains('#')
    {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host.is_empty()
        || !host.contains('.')
        || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    let port = match port {
        Some(raw) => {
            if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let port: u16 = raw.parse().ok()?;
            if port == 0 {
                return None;
            }
            (port != 443).then_some(port)
        }
        None => None,
    };
    let mut base = format!("https://{}", host.to_ascii_lowercase());
    if let Some(port) = port {
        base.push_str(&format!(":{port}"));
    }
    base.push_str(tail.trim_end_matches('/'));
    Some(base)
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

/// Drops the answers the versions before the project's own file kept in `storage`, answering whether
/// there were any. A project id and its name went together, so both go here.
fn forget_legacy(scope: &str) -> bool {
    let mut dropped = false;
    for name in LEGACY_NAMES {
        dropped |= forget(&namespaced(name, scope));
    }
    for key in [LEGACY_PROJECT_KEY, LEGACY_DECISION_KEY] {
        dropped |= forget(key);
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

/// Drops a remembered answer, answering whether there was one to drop.
fn forget(key: &str) -> bool {
    let had = remembered(key).is_some();
    let _ = host::storage::delete(key);
    had
}

/// 清除全部重来: the project's answer file back to the blank manual it starts with, the answers the
/// versions before it kept in `storage` gone, and the destinations this machine was told to write gone
/// with them. The next upload asks everything again, and an upload from outside the window needs a
/// person to agree to a project before it sends.
pub fn forget_answers(scope: &str) -> Result<String, Error> {
    let had = match Mapping::load(scope) {
        Ok(map) => map.filled(),
        // A file the plugin cannot read is still a file of answers; emptying it is what was asked.
        Err(_) => true,
    };
    let legacy = forget_legacy(scope);
    let (remembered, agreed) = remote::forget(scope);
    if !had && !legacy && !remembered && !agreed {
        return Ok(format!("{} 里没有记住任何去处，下次上传会照常问。", mapping::PATH));
    }
    Mapping::default().store(scope)?;
    let also = match (legacy, remembered, agreed) {
        (true, true, true) => "，连同旧版本存在插件存储里的答案、这台机器记下的答案和确认过的落点",
        (true, true, false) => "，连同旧版本存在插件存储里的答案和本仓库在这台机器上记下的答案",
        (true, false, true) => "，连同旧版本存在插件存储里的答案和这台机器确认过的落点",
        (true, false, false) => "，连同旧版本存在插件存储里的答案",
        (false, true, true) => "，连同本仓库在这台机器上记下的答案和确认过的落点",
        (false, true, false) => "，连同本仓库在这台机器上记下的答案",
        (false, false, true) => "，连同这台机器确认过的落点",
        (false, false, false) => "",
    };
    Ok(format!("已清空 {}{also}：下次上传会重新问。设置页里写死的目录和导入方式仍按设置页走。", mapping::PATH,))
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
pub(crate) enum Decision {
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

    pub(crate) fn label(self) -> &'static str {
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

    pub(crate) fn from_id(id: &str) -> Option<Self> {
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
