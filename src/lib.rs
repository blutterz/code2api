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
//! `openapi` turns those routes into the document an API tool imports, and `apifox` is the upload:
//! the questions asked, the request sent, and the counters that came back.
//! `mapping` is where those answers live: `.openidea/code2api.toml`, a file in the project, so what
//! an upload asked once stays readable, editable and clearable instead of locked in a store.
//! `state` is the host end of it: the same scan read through the IDE's file APIs, and the rows the
//! Endpoints panel shows.
//!
//! The findings go where the IDE already looks for them: `[[contributes.endpoints]]` fills its
//! Endpoints panel, Search Everywhere and `.http` completion, and the `scan` command answers with
//! what the project serves. The `upload` command takes a controller or a package from the context
//! menu to an Apifox project. `project`, `check`, `mapping` and `forget` are the settings page's
//! buttons: which Apifox project this one uploads to, whether the token works, the file the answers
//! are in, and clearing them all.

pub mod apifox;
pub mod config;
pub mod lang;
pub mod mapping;
pub mod openapi;
pub mod resolve;
pub mod route;
pub mod schema;
mod state;

use openidea_plugin::endpoints::{Endpoint, EndpointsProvider};
use openidea_plugin::{Error, Invocation, NotificationLevel, Plugin, host, register_plugin};
use state::{Host, Report};

/// The plugin: the two host surfaces, over one scan. It caches nothing — the host keeps the route
/// list until a file the manifest names changes, so a copy here could only go stale.
#[derive(Default)]
pub struct Code2Api;

impl Code2Api {
    /// Reads the project's routes through the host. Needs `project.read`.
    fn report(ctx: &Invocation) -> Result<(Host, Report), Error> {
        let host = Host::open(ctx.project().ok_or("no open project")?)?;
        let report = host.report();
        Ok((host, report))
    }
}

impl Plugin for Code2Api {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        let line = match id {
            "scan" => Self::report(ctx)?.1.summary(),
            "upload" => {
                let (host, mut report) = Self::report(ctx)?;
                let mut selected = ctx.selected_paths();
                if selected.is_empty() {
                    // The editor's right-click menu runs on the focused file and carries no selection.
                    if let Some(editor) = ctx.editor() {
                        selected.push(editor.path());
                    }
                }
                let routes = host.scoped(&report.routes, &selected);
                let name = host.name().to_string();
                let scope = host.scope().to_string();
                // The document is built inside the upload, after the settings' folder is known, from
                // the project this scan already parsed.
                apifox::upload(&scope, &routes, &name, &mut |list, under, models| {
                    report.document(list, &name, under, models)
                })?
            }
            // The settings-page buttons: which Apifox project, whether the token works, dropping the
            // answers this project remembered, and opening the file they are remembered in.
            "project" => apifox::choose_project(&state::scope(ctx)?)?,
            "forget" => apifox::forget_answers(&state::scope(ctx)?)?,
            "check" => apifox::check(&state::scope(ctx)?)?,
            "mapping" => apifox::open_mapping(&state::scope(ctx)?)?,
            other => return Err(Error::Invalid(format!("code2api: unknown command {other}"))),
        }; // The host shows a command's message nowhere, so the answer goes out as a notification.
        host::notify(NotificationLevel::Info, "code2api", &line);
        Ok(None)
    }
}

impl EndpointsProvider for Code2Api {
    fn endpoints(&mut self, ctx: &Invocation) -> Result<Vec<Endpoint>, Error> {
        let (host, report) = Self::report(ctx)?;
        Ok(host.endpoints(&report.routes))
    }
}

register_plugin!(Code2Api, endpoints);
