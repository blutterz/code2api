//! The project as the scanner sees it, read through the host.
//!
//! `resolve::Sources` is the only way the layers below reach the filesystem, and this is the one
//! implementation that asks the IDE: files listed by glob, read as the editor holds them. It also
//! turns a scan into the rows the Endpoints panel lists, validating each against what the host
//! accepts so one unreadable route cannot drop the rest of the project's with it.

use crate::config::Prefs;
use crate::lang::issue::Issue;
use crate::openapi::{self, Built};
use crate::resolve::{Classes, Config, Index, Sources, is_build_output, source_lang};
use crate::route::{Route, scan};
use openidea_plugin::endpoints::Endpoint;
use openidea_plugin::{Error, Invocation, Location, Position, Project, Range, host};
use std::collections::BTreeSet;

/// Source files read per project. Past this a scan keeps the files it listed and says so, rather
/// than failing: a huge tree is still worth half a route list.
const SOURCE_LIMIT: u32 = 5000;
/// Config and rules files read per project.
const SETTINGS_LIMIT: u32 = 500;

/// The host's limits for one endpoint. Longer than these, the route is left out of the panel.
const MAX_PATH: usize = 8192;

/// The line a wide read puts in the status bar while it works.
const SCAN_TASK: &str = "code2api: 读取这个工程的接口";

/// What a scan found: the routes, the sources they were read from, and the files that cost a
/// complaint on the way. The index and the config stay so an upload can read the field models the
/// handlers' types name without parsing the project a second time.
pub struct Report {
    pub routes: Vec<Route>,
    pub issues: Vec<Issue>,
    /// Sources parsed.
    pub files: usize,
    index: Index,
    cfg: Config,
}

impl Report {
    /// One line saying what the scan is worth, for the command's message and the panel's header.
    pub fn summary(&self) -> String {
        let controllers: BTreeSet<&str> = self.routes.iter().map(|r| r.class.as_str()).collect();
        let mut out = format!(
            "{} 个接口，来自 {} 个控制器（已解析 {} 个源文件）",
            self.routes.len(),
            controllers.len(),
            self.files
        );
        if !self.issues.is_empty() {
            out.push_str(&format!("，{} 条提示", self.issues.len()));
        }
        out
    }

    /// The OpenAPI document for `routes`, with the data models read from the project's own types.
    /// `models_under` names the folder those models are filed in, beside `under` for the endpoints.
    pub fn document(&mut self, routes: &[Route], title: &str, under: &str, models_under: &str) -> Built {
        // The two borrows are of separate fields: the class table reads the index, the model reader
        // writes the rules it applies as it goes.
        let Report { index, cfg, .. } = self;
        openapi::with_models(routes, title, under, models_under, &Classes::new(index), cfg)
    }
}

/// The files a scan reads: handlers and the sources their constants live in, the Spring config
/// their `${…}` placeholders name, and the rules files that decide what stays out.
const GLOBS: &[(&str, u32)] = &[
    ("**/*.java", SOURCE_LIMIT),
    ("**/*.kt", SOURCE_LIMIT),
    ("**/*.kts", SOURCE_LIMIT),
    ("**/application*.yml", SETTINGS_LIMIT),
    ("**/application*.yaml", SETTINGS_LIMIT),
    ("**/application*.properties", SETTINGS_LIMIT),
    ("**/bootstrap*.yml", SETTINGS_LIMIT),
    ("**/bootstrap*.yaml", SETTINGS_LIMIT),
    ("**/bootstrap*.properties", SETTINGS_LIMIT),
    ("**/.apifox-helper.properties", SETTINGS_LIMIT),
    ("**/.code2api.properties", SETTINGS_LIMIT),
];

/// One open project: its file list, and reads through the host.
pub struct Host {
    project: Project,
    /// The root, with `/` separators and no trailing one.
    root: String,
    /// `(project-relative, as the host reported it)` for every file the scan may read.
    files: Vec<(String, String)>,
}

impl Host {
    /// Lists what a scan needs. Needs `project.read`.
    pub fn open(project: Project) -> Result<Self, Error> {
        let root = normalized(&project.root()?);
        let mut files: Vec<(String, String)> = Vec::new();
        for (glob, limit) in GLOBS {
            for path in project.find_files(glob, *limit)? {
                let host_path = normalized(&path);
                let relative = host_path.strip_prefix(&root).unwrap_or(&host_path).trim_start_matches('/').to_string();
                if is_build_output(&relative) || files.iter().any(|(r, _)| r == &relative) {
                    continue;
                }
                files.push((relative, path));
            }
        }
        files.sort();
        Ok(Self { project, root, files })
    }

    /// The project's own folder name, which is what an uploaded document is called after.
    pub fn name(&self) -> &str {
        self.root.rsplit('/').next().unwrap_or(&self.root)
    }

    /// What a remembered answer belongs to. `storage` is shared by every project, so an upload's
    /// answers are keyed by this.
    pub fn scope(&self) -> &str {
        &self.root
    }

    /// A picked save path as the export takes it, beside whether it stayed where it was picked.
    /// The host only writes inside the project, so a path outside the root falls back to the root's
    /// own `openapi.json`; the caller says so rather than writing somewhere the person did not see.
    pub fn destination(&self, picked: &str) -> (String, bool) {
        let mut path = normalized(picked);
        if !path.to_ascii_lowercase().ends_with(".json") {
            path.push_str(".json");
        }
        // Bytes, not str slices: a Chinese folder name in the root would cut mid-character.
        let (picked_, root_) = (path.as_bytes(), self.root.as_bytes());
        let inside = picked_.len() > root_.len()
            && picked_[root_.len()] == b'/'
            && picked_[..root_.len()].eq_ignore_ascii_case(root_);
        if inside { (path, false) } else { (format!("{}/openapi.json", self.root), true) }
    }

    /// Writes a file inside the project, creating the directories it needs. Needs `project.write`.
    pub fn write(&self, path: &str, text: &str) -> Result<(), Error> {
        self.project.write_file(path, text)
    }

    /// The open project, for the reads that go past a file list: git and what the filesystem knows
    /// about a path. Needs `vcs.read` for the repository's own answers.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Whether the scan sees this project-relative path at all, as a file or as a folder holding one.
    /// A name the project does not have is not a file the round touched, and saying so beats circling
    /// nothing while agreeing that it looked.
    pub fn has(&self, relative: &str) -> bool {
        self.files.iter().any(|(file, _)| {
            file == relative
                || (relative.len() < file.len()
                    && file.starts_with(relative)
                    && file[relative.len()..].starts_with('/'))
        })
    }

    /// The routes a right-click covers: one controller's, one package's, or — with nothing selected
    /// — the whole project's. A path is matched as a file or as a directory, whichever it is.
    pub fn scoped(&self, routes: &[Route], selected: &[String]) -> Vec<Route> {
        if selected.is_empty() {
            return routes.to_vec();
        }
        let chosen: Vec<String> = selected.iter().map(|p| self.relative(p)).collect();
        routes
            .iter()
            .filter(|r| {
                chosen.iter().any(|c| {
                    &r.file == c
                        || (c.len() < r.file.len() && r.file.starts_with(c) && r.file[c.len()..].starts_with('/'))
                })
            })
            .cloned()
            .collect()
    }

    /// A host path as the scan spells it: relative to the root, with `/`.
    pub(crate) fn relative(&self, path: &str) -> String {
        normalized(path).strip_prefix(&self.root).unwrap_or(path).trim_start_matches('/').to_string()
    }

    /// Parses the project and answers what HTTP it serves.
    ///
    /// A project of a couple thousand sources costs more CPU than one bare host call is given, and
    /// the host widens a call's share only from the moment that call reports a task — so a list this
    /// wide says so before reading its first file rather than after the four-hundredth, which on a
    /// slow machine is the difference between a panel and a timeout. A narrow list of huge files
    /// reaches the same promise on its first chunk. Under one chunk either way, the call was ending
    /// inside its budget, and a task that flickers within a refresh is noise.
    ///
    /// The count travels as the task's total, so the bar fills and the row closes: a read that only
    /// ever says how much it has done looks, from the status bar, exactly like a read that is stuck.
    pub fn report(&self) -> Report {
        let total = self.sources() as u32;
        let mut task = (total as usize >= Index::WATCH).then(|| host::begin_task(SCAN_TASK, false));
        let mut index = Index::scan_all_watched(self, &mut |files, bytes| {
            if task.is_none() && bytes < Index::WATCH_BYTES {
                return;
            }
            let task = task.get_or_insert_with(|| host::begin_task(SCAN_TASK, false));
            task.report(files as u32, Some(total), Some(&format!("已读 {files} 个源文件")));
        });
        drop(task);
        let mut cfg = Config::load_with(self, &prefs());
        let routes = scan(&index, &mut cfg);
        let files = index.models().count();
        let mut issues = std::mem::take(&mut index.issues);
        issues.extend(std::mem::take(&mut cfg.issues));
        Report { routes, issues, files, index, cfg }
    }

    /// How many of the listed files a scan parses, known before reading any of them.
    fn sources(&self) -> usize {
        self.files.iter().filter(|(relative, _)| source_lang(relative).is_some()).count()
    }

    /// The scan as the IDE lists it: one row per route, at the handler that declares it. The host
    /// throws away a whole batch over one row it cannot read, so a route past its limits stays out
    /// of the panel instead of taking the project's other routes with it.
    /// The family is named with the plugin in front of it: the panel groups rows by this string, and
    /// the IDE's own scan files the same routes under the bare `Spring` / `JAX-RS`, so a row that
    /// cannot say who read it is indistinguishable from the one the IDE guessed.
    pub fn endpoints(&self, routes: &[Route]) -> Vec<Endpoint> {
        routes
            .iter()
            .filter(|r| listable(r))
            .map(|r| Endpoint {
                method: r.method.clone().filter(|m| is_verb(m)),
                path: r.path.clone(),
                framework: format!("code2api · {}", r.framework),
                handler: Some(format!("{}#{}", r.class, r.function)),
                location: Location {
                    path: self.absolute(&r.file),
                    range: Range::new(Position::new(r.line, 0), Position::new(r.line, 0)),
                },
            })
            .collect()
    }

    /// The host's own spelling of a project-relative path, so a location opens where the IDE expects.
    fn absolute(&self, relative: &str) -> String {
        self.files
            .iter()
            .find(|(r, _)| r == relative)
            .map(|(_, path)| path.clone())
            .unwrap_or_else(|| relative.to_string())
    }
}

impl Sources for Host {
    fn paths(&self) -> Vec<String> {
        self.files.iter().map(|(relative, _)| relative.clone()).collect()
    }

    fn read(&self, path: &str) -> Option<String> {
        let absolute = self.absolute(path);
        self.project.read_file(&absolute).ok()
    }

    /// The scan's reads, asked a chunk at a time: one round trip per 256 files rather than one per
    /// file.
    fn read_many(&self, paths: &[&str]) -> Vec<Option<String>> {
        let absolute: Vec<String> = paths.iter().map(|path| self.absolute(path)).collect();
        read_within(self, &absolute.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

/// `Project::read_files` for one chunk. The host takes at most 512 paths and 16 MiB of text per
/// call and says so with `Invalid`, which a file count cannot predict, so a chunk that comes back
/// too heavy is asked again in halves. Any other refusal reads the older way, one call per file.
fn read_within(host: &Host, paths: &[&str]) -> Vec<Option<String>> {
    match host.project.read_files(paths) {
        Ok(texts) => texts,
        Err(Error::Invalid(_)) if paths.len() > 1 => {
            let (head, tail) = paths.split_at(paths.len() / 2);
            let mut texts = read_within(host, head);
            texts.extend(read_within(host, tail));
            texts
        }
        Err(_) => paths.iter().map(|path| host.project.read_file(path).ok()).collect(),
    }
}

/// What the recognition settings page says, read fresh every scan: the plugin caches nothing, so
/// turning a switch takes effect on the next scan, export or upload without any event to wait for.
fn prefs() -> Prefs {
    Prefs {
        jaxrs: host::setting_bool("jaxrs"),
        jackson: host::setting_bool("jackson"),
        gson: host::setting_bool("gson"),
        fastjson: host::setting_bool("fastjson"),
        swagger3: host::setting_bool("swagger3"),
        swagger2: host::setting_bool("swagger2"),
        validation: host::setting_bool("validation"),
        paging: host::setting_bool("paging"),
        max_deep: host::setting_number("max_deep"),
        rules: host::setting_string("rules"),
    }
}

/// A path with `/` separators and no trailing one, so a prefix test works whichever way the host
/// spells the root.
fn normalized(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// The window's project root, without listing a single file: what an upload's answers are
/// remembered under. The settings page's buttons need it and nothing else of the project.
pub fn scope(ctx: &Invocation) -> Result<String, Error> {
    let project = ctx.project().ok_or("没有打开的工程：先打开一个再试")?;
    Ok(normalized(&project.root()?))
}

/// Whether the host takes a route at all: a path written as an endpoint, and a verb it recognises.
fn listable(route: &Route) -> bool {
    let path = &route.path;
    path.starts_with('/')
        && path.len() <= MAX_PATH
        && !path.chars().any(|c| c.is_whitespace() || c.is_control())
        && route.method.as_ref().is_none_or(|m| is_verb(m))
        && !route.framework.is_empty()
        && route.framework.len() <= 256
}

/// Whether the host accepts a verb: up to 32 characters of `A-Z` and `-`.
fn is_verb(method: &str) -> bool {
    !method.is_empty() && method.len() <= 32 && method.chars().all(|c| c.is_ascii_uppercase() || c == '-')
}
