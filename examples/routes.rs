//! Prints the routes a project on disk serves: `cargo run --example routes -- <dir>`.
//!
//! The plugin's own scan runs inside the IDE; this reads the same files straight from the
//! filesystem, so a scanner change can be checked against a real project without launching it.

use code2api::resolve::{Config, Index, MemorySources, is_build_output, is_source};
use code2api::route::scan;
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
