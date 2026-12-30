//! code2api — the API a project serves, read from its controllers instead of written by hand.
//!
//! `lang` is the reader: it turns Java/Kotlin source into a declaration model that the
//! resolver, schema builder and route scanner consume. Nothing in `lang` touches the host.
//! `config` reads the project's rules files, which decide what stays out of that model's
//! exported view. `resolve` joins the two: the tree indexed once, names resolved inside it,
//! constants folded, and the placeholders the rules files write answered from `application.yml`.
//! `route` reads the annotations through that join and answers what HTTP the project serves.
//! `schema` reads a type as data: what JSON a type written in a handler or a field arrives as, and the
//! models a document files them in.
//! `openapi` turns those routes into the document an API tool imports, `apifox` is the upload:
//! the questions asked, the request sent, and the counters that came back, and `export` is the same
//! document written to a file of the person's choosing — the OpenAPI out, the Apifox left out.
//! `mapping` is where those answers live: `.openidea/code2api.toml`, a file in the project, so what
//! an upload asked once stays readable, editable and clearable instead of locked in a store.
//! `view` is that file as a table: one row per code module, showing the words Apifox displays with the
//! ids the file keeps, and writing an edit back after answering a typed name with its id.
//! `results` is the other table: one row per uploaded batch, holding the counters the answer carried
//! and the error it said, which the summary line flattens and drops.
//! `state` is the host end of it: the same scan read through the IDE's file APIs, and the rows the
//! Endpoints panel shows.
//! `agent` is the same scan and the same upload answered to a model instead of a person: the two MCP
//! tools that let an AI finish a round by sending what it just changed, with no window to ask in.
//!
//! The findings go where the IDE already looks for them: `[[contributes.endpoints]]` fills its
//! Endpoints panel, Search Everywhere and `.http` completion, and the `scan` command answers with
//! what the project serves. The `upload` command takes a controller or a package from the context
//! menu to an Apifox project; the `export` one writes that project's document to an `openapi.json`
//! instead, for whoever does not upload at all. `blutterz_code2api__list_endpoints` and
//! `blutterz_code2api__upload_apifox` answer the same two things to a model driving the round: JSON, and
//! a stop on the answers nobody has given instead of a question nobody is there to hear.
//! `project`, `check`, `mapping`, `targets` and
//! `forget` are the settings page's buttons: which Apifox project this one uploads to, whether the
//! token works, the file the answers are in, the table over it, and clearing them all.

mod agent;
pub mod apifox;
mod changed;
pub mod config;
pub mod export;
pub mod lang;
pub mod mapping;
pub mod openapi;
pub mod remote;
pub mod resolve;
pub mod results;
pub mod route;
pub mod schema;
mod state;
pub mod view;

use apifox::Outcome;
use mapping::Mapping;
use openidea_plugin::endpoints::{Endpoint, EndpointsProvider};
use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{Error, Invocation, NotificationLevel, Plugin, host, register_plugin};
use route::Route;
use state::{Host, Report};

/// The plugin: the two host surfaces, over one scan. It caches nothing — the host keeps the route
/// list until a file the manifest names changes, so a copy here could only go stale. Only the tables'
/// own view state (sort, selection, the last thing it said, the last upload's rows) and the batch the
/// agent last showed a person are carried between calls.
#[derive(Default)]
pub struct Code2Api {
    targets: view::State,
    results: results::State,
    /// What `list_endpoints` last handed out for a round the repository picked, spelled the way
    /// `upload_apifox` compares it: see [`crate::apifox::fingerprint`].
    preview: Option<String>,
}

impl Code2Api {
    /// Writes the table back after an answer landed, and says so when it did not: the file is the
    /// memory, so a write that failed has to be said out loud rather than shown as an edit that took.
    /// What the next render shows, and the step 撤销 can take, come from the write rather than the wish:
    /// a refused store leaves both alone.
    fn keep(&mut self, scope: &str, was: Option<Mapping>, map: &Mapping) {
        match map.store(scope) {
            Ok(()) => self.targets.wrote(was, map.clone(), Mapping::stamp(scope)),
            Err(error) => self.targets.say(&format!("写 {} 失败：{error}", mapping::PATH)),
        }
    }

    /// Reads the project's routes through the host. Needs `project.read`.
    fn report(ctx: &Invocation) -> Result<(Host, Report), Error> {
        let host = Host::open(ctx.project().ok_or("no open project")?)?;
        let report = host.report();
        Ok((host, report))
    }

    /// What an upload or an export is asked over: the selected files, or the one under the editor when
    /// the menu came from there and carried no selection.
    fn aimed(ctx: &Invocation) -> Vec<String> {
        let mut selected = ctx.selected_paths();
        if selected.is_empty()
            && let Some(editor) = ctx.editor()
        {
            selected.push(editor.path());
        }
        selected
    }

    /// One upload over `routes`, for the command and for the agent's tool alike: the document is built
    /// inside it, after the settings' folder is known, from the project this scan already parsed.
    /// `headless` is the agent's path, where nobody is asked.
    /// `told` hears each batch as it answers, and the rows land before the complaint goes out either
    /// way: the batches that answered are worth reading even when the next one did not.
    fn uploaded(
        &mut self,
        host: &Host,
        report: &mut Report,
        routes: &[Route],
        headless: bool,
        told: &mut dyn FnMut(&str, &Outcome),
    ) -> Result<String, Error> {
        let name = host.name().to_string();
        let scope = host.scope().to_string();
        let mut rows: Vec<results::Entry> = Vec::new();
        let mut build = |list: &[Route], under: &str, models: &str| report.document(list, &name, under, models);
        let mut kept = |label: &str, outcome: &Outcome| {
            rows.push(results::Entry { label: label.to_string(), outcome: outcome.clone() });
            told(label, outcome);
        };
        let line = match headless {
            true => apifox::upload_headless(&scope, routes, &name, &mut build, &mut kept),
            false => apifox::upload(&scope, routes, &name, &mut build, &mut kept),
        };
        self.results.keep(rows);
        host::refresh_view(results::ID);
        // The run pins the answers it was given into the file. Nothing is carried past it into the
        // table: the file this write moved is read again at the next render, which is what the table's
        // own pending copy is now checked against.
        host::refresh_view(view::ID);
        line
    }
}

impl Plugin for Code2Api {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        let line = match id {
            "scan" => Self::report(ctx)?.1.summary(),
            "upload" => {
                let (host, mut report) = Self::report(ctx)?;
                let routes = host.scoped(&report.routes, &Self::aimed(ctx));
                self.uploaded(&host, &mut report, &routes, false, &mut |_, _| {})?
            }
            "export" => {
                let (host, mut report) = Self::report(ctx)?;
                let routes = host.scoped(&report.routes, &Self::aimed(ctx));
                let name = host.name().to_string();
                export::run(&host, &mut report, &routes, &name)?
            }
            // The settings-page buttons: which Apifox project, whether the token works, dropping the
            // answers this project remembered, and opening the file they are remembered in.
            "project" => apifox::choose_project(&state::scope(ctx)?)?,
            "forget" => {
                let scope = state::scope(ctx)?;
                // Cleared from the settings page or the palette, the table's 撤销 is still the way back
                // into the file — so this path keeps the same snapshot the button in the table takes.
                let was = mapping::Mapping::load(&scope).unwrap_or_default();
                let said = apifox::forget_answers(&scope)?;
                // Cleared from the settings page, and the table would go on showing the rows it held.
                self.targets.wrote(Some(was), Mapping::default(), Mapping::stamp(&scope));
                host::refresh_view(view::ID);
                said
            }
            "check" => apifox::check(&state::scope(ctx)?)?,
            "save_token" => apifox::save_token()?,
            "mapping" => apifox::open_mapping(&state::scope(ctx)?)?,
            "targets" => {
                host::reveal_view(view::ID)?;
                format!("表格就是 {}：双击一格直接改，填名字会去 Apifox 的列表里对出 ID。", mapping::PATH)
            }
            "results" => {
                host::reveal_view(results::ID)?;
                "每批一行：接口与数据模型的计数，和 Apifox 说回的错。跑一次上传就填上。".to_string()
            }
            other => return Err(Error::Invalid(format!("code2api: unknown command {other}"))),
        }; // The host shows a command's message nowhere, so the answer goes out as a notification.
        host::notify(NotificationLevel::Info, "code2api", &line);
        Ok(None)
    }
}

/// The two tables the plugin shows: the answers over `.openidea/code2api.toml`, and the last upload's
/// counters. The first is read from the file and written back into it — a cell typed as a name is
/// answered with the id Apifox gives it, so the row lands as `名称 (ID)` and the next upload reads a
/// number it does not have to look up again. The second only shows what the answer said.
impl Views for Code2Api {
    fn render(&mut self, view: &str, _viewport: Option<Viewport>, ctx: &Invocation) -> Result<View, Error> {
        // The result table reads nothing: its rows came out of the upload that filled it.
        if view == results::ID {
            return Ok(results::render(&self.results));
        }
        if view != view::ID {
            return Err(Error::NotFound(view.to_string()));
        }
        let scope = state::scope(ctx)?;
        Ok(match mapping::Mapping::load(&scope) {
            Ok(map) => {
                // The file as it reads, and the fingerprint saying whether an edit's pending answer is
                // still that file. Someone who moved it by hand gets what they left there.
                let map = self.targets.taking(map, Mapping::stamp(&scope));
                view::render(&self.targets, &map)
            }
            Err(error) => view::broken(&error.to_string()),
        })
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        // An order click is the only thing the result table takes: it edits nothing, and the rows are
        // what Apifox answered.
        if view == results::ID {
            if results::edit(&mut self.results, event) {
                host::refresh_view(results::ID);
            }
            return Ok(());
        }
        if view != view::ID {
            return Err(Error::NotFound(view.to_string()));
        }
        let scope = state::scope(ctx)?;
        let mut map = match mapping::Mapping::load(&scope) {
            Ok(map) => map,
            Err(error) => {
                // Nothing is written over a file this cannot read; the person editing it is told why.
                self.targets.say(&error.to_string());
                host::refresh_view(view::ID);
                return Ok(());
            }
        };
        // The file as it reads, before this event touches it. Cloned for every event because a project
        // has a handful of rows, and the arms that write are the ones that hand it to 撤销.
        let was = map.clone();
        match view::edit(&mut self.targets, &mut map, event) {
            view::Edit::Nothing | view::Edit::Redraw => {}
            view::Edit::Store => {
                match apifox::complete(&scope, &mut map) {
                    Ok(left) if left.is_empty() => {}
                    Ok(left) => self.targets.say(&left.join("；")),
                    Err(error) => self.targets.say(&format!("对 Apifox 的列表失败：{error}")),
                }
                self.keep(&scope, Some(was), &map);
            }
            // The row is filled by the same questions an upload asks, so nothing here is written until
            // every one of them is answered.
            view::Edit::Ask(at) => match apifox::edit_row(&scope, &mut map, at) {
                Ok(Some(said)) => {
                    self.targets.say(&said);
                    self.keep(&scope, Some(was), &map);
                }
                Ok(None) => self.targets.say("问题关掉了，这一行没动"),
                Err(error) => self.targets.say(&error.to_string()),
            },
            view::Edit::Open => match apifox::open_mapping(&scope) {
                Ok(said) => self.targets.say(&said),
                Err(error) => self.targets.say(&error.to_string()),
            },
            view::Edit::Clear => {
                // The rows go, and with them what this machine remembers of the repository's remote.
                // Only the first part can be handed back.
                match apifox::forget_answers(&scope) {
                    Ok(said) => {
                        self.targets.wrote(Some(was), Mapping::default(), Mapping::stamp(&scope));
                        self.targets.say(&said)
                    }
                    Err(error) => self.targets.say(&error.to_string()),
                }
            }
            view::Edit::Undo => match self.targets.undone() {
                None => self.targets.say(&format!("没有可撤销的改动：撤销只管上一次写 {} 的那一下", mapping::PATH)),
                Some(undo) => {
                    let mut said = format!("已撤销：{} 行旧答案写回 {}", undo.rows(), mapping::PATH);
                    if undo.wiped_memory() {
                        said.push_str("；这台机器按 Git 远端记住的那份回不来，下次上传会重新记");
                    }
                    // The step back is the end of it, not another thing to take back.
                    self.keep(&scope, None, undo.back());
                    self.targets.say(&said);
                }
            },
        }
        host::refresh_view(view::ID);
        Ok(())
    }
}

impl EndpointsProvider for Code2Api {
    fn endpoints(&mut self, ctx: &Invocation) -> Result<Vec<Endpoint>, Error> {
        let (host, report) = Self::report(ctx)?;
        Ok(host.endpoints(&report.routes))
    }
}

register_plugin!(Code2Api, endpoints, views, mcp);
