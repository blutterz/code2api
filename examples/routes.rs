//! Prints the routes a project on disk serves: `cargo run --example routes -- <dir> [Model]`.
//! Naming a model prints the JSON the document would file it as.
//!
//! The plugin's own scan runs inside the IDE; this reads the same files straight from the
//! filesystem, so a scanner change can be checked against a real project without launching it.

use code2api::resolve::{Classes, Config, Index, MemorySources, is_build_output, is_source};
use code2api::route::{Route, scan};
use code2api::schema::{Ctx, Registry};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let root = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: cargo run --example routes -- <project-dir>");
        std::process::exit(2);
    });
    let root = PathBuf::from(root);
    let mut src = MemorySources::new();
    let mut unread = 0usize;
    walk(&root, &root, &mut src, &mut unread);
    // The host gives an endpoints call two seconds and a command five; this is the CPU half of that.
    let started = Instant::now();
    let index = Index::scan_all(&src);
    let parsed = started.elapsed();
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let took = started.elapsed();
    for route in &routes {
        let bound = route
            .args
            .iter()
            .map(|p| {
                format!(
                    "{} {}{}{}",
                    p.source.label(),
                    p.name,
                    p.ty.as_ref().map(|t| format!(": {}", t.display())).unwrap_or_default(),
                    if p.required { "" } else { "?" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let ret = route.returns.as_ref().map(|t| t.display()).unwrap_or_else(|| "-".to_string());
        println!(
            "{}  {}:{}  {}#{}  ({}) -> {}",
            route.display(),
            route.file,
            route.line,
            route.class,
            route.function,
            bound,
            ret
        );
    }
    println!("{} routes, {} sources read", routes.len(), index.models().count());
    let typed = routes.iter().filter(|r| !r.args.is_empty() || r.returns.is_some()).count();
    let bodies = routes
        .iter()
        .filter(|r| {
            r.args.iter().any(|p| matches!(p.source, code2api::route::Source::Body | code2api::route::Source::Form))
        })
        .count();
    let models = routes.iter().filter(|r| r.args.iter().any(|p| p.source == code2api::route::Source::Model)).count();
    println!(
        "{typed} routes carry a signature, {bodies} take a body or a part, {models} build an argument from request fields"
    );
    println!("{took:?} ({} parsing, {:?} rules and config)", parsed.as_millis(), took - parsed);
    let want = std::env::args().nth(2);
    let named = want.clone().filter(|w| !w.starts_with("--"));
    read_models(&Classes::new(&index), &mut cfg, &routes, named.as_deref());
    // `--doc=<path part>` writes the document an upload of the matching routes would send, so a real
    // project's shapes can be read without the IDE and without reaching the network.
    if let Some(part) = want.clone().and_then(|w| w.strip_prefix("--doc=").map(str::to_string)) {
        let chosen: Vec<Route> = routes.iter().filter(|r| r.file.contains(&part)).cloned().collect();
        let built = code2api::openapi::with_models(&chosen, "example", "", "", &Classes::new(&index), &mut cfg);
        let text = serde_json::to_string_pretty(&built.doc).unwrap();
        let out = PathBuf::from(format!("doc-{}.json", part.replace(['/', '.'], "_")));
        std::fs::write(&out, &text).unwrap();
        println!(
            "{} operations, {} models, {} notes → {}",
            chosen.len(),
            built.doc["components"].as_object().map_or(0, |h| h["schemas"].as_object().unwrap().len()),
            built.notes.len(),
            out.display()
        );
        for note in &built.notes {
            println!("note: {note}");
        }
    }
    for missing in routes.iter().flat_map(|r| &r.unresolved) {
        println!("unresolved: {missing}");
    }
    for issue in index.issues.iter().chain(&cfg.issues).take(20) {
        println!("{}: {}", issue.rule, issue.message);
    }
    if unread > 0 {
        println!("{unread} files could not be read");
    }
}

/// What the endpoints would file as data models, and grouped, what the reader had to give up on.
/// `want` names one model to print whole.
fn read_models(classes: &Classes<'_>, cfg: &mut Config, routes: &[Route], want: Option<&str>) {
    let mut registry = Registry::new(classes, cfg);
    let mut read = 0usize;
    for route in routes {
        let Some(decl) = classes.at(&route.class) else { continue };
        let ctx = Ctx::at(&decl);
        read += 1;
        for arg in &route.args {
            if let Some(ty) = &arg.ty {
                registry.of(ty, &ctx);
            }
        }
        if let Some(ty) = &route.returns {
            let at = route.returns_in.as_deref().unwrap_or(&route.class);
            if let Some(held) = classes.at(at) {
                registry.of(ty, &Ctx::at(&held));
            } else {
                registry.of(ty, &ctx);
            }
        }
    }
    let notes = std::mem::take(&mut registry.notes);
    let parts = registry.parts();
    let filed = parts.as_object().map(|held| held.len()).unwrap_or(0);
    println!("{filed} models behind the signatures of {read} endpoints, {} notes", notes.len());
    let mut reasons: HashMap<&str, (usize, String)> = HashMap::new();
    for note in &notes {
        let reason = note.split_once('：').map(|(_, rest)| rest).unwrap_or(note);
        let here = reasons.entry(reason).or_insert((0, note.clone()));
        here.0 += 1;
    }
    let mut reasons = reasons.into_iter().collect::<Vec<_>>();
    reasons.sort_by_key(|a| std::cmp::Reverse(a.1.0));
    for (reason, (at, example)) in reasons.into_iter().take(8) {
        println!("{at}× {reason}  e.g. {example}");
    }
    // The names with no source: what a platform table would grow from.
    let mut absent = notes.iter().filter_map(|n| n.strip_suffix("：项目里没有这个类型")).collect::<Vec<_>>();
    absent.sort_unstable();
    absent.dedup();
    if !absent.is_empty() {
        println!("{} distinct names had no source: {}", absent.len(), absent.join(", "));
    }
    if let Some(name) = want {
        match parts.get(name) {
            Some(one) => println!("{name}: {}", serde_json::to_string_pretty(one).unwrap_or_default()),
            None => println!("{name}: no such model"),
        }
    }
}

/// Collects the files a scan reads under `dir`, keyed by their path relative to `root`.
fn walk(root: &Path, dir: &Path, src: &mut MemorySources, unread: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if is_build_output(&relative) {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, src, unread);
        } else if wanted(&relative) {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    src.add(&relative, &text);
                }
                Err(_) => *unread += 1,
            }
        }
    }
}

/// What a scan reads: handlers, the rules files, and the config their placeholders name.
fn wanted(path: &str) -> bool {
    let name = name(path);
    is_source(path) || code2api::config::is_rules_file(name) || code2api::resolve::config::is_spring_config(name)
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
