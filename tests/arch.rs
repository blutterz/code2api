//! The layer boundaries the crate is organised by, read from the sources rather than trusted from
//! the docs: a layer may use the ones below it and never the ones above, and only the host end of
//! the plugin talks to the IDE.

use std::path::{Path, PathBuf};

/// What each directory may not name: `lang` parses text and knows no project, `resolve` interprets
/// names and knows no HTTP, `route` reads mappings and knows no host.
const BOUNDS: &[(&str, &[&str])] = &[
    ("lang", &["crate::resolve", "crate::route", "crate::config", "RuleBook", "openidea_plugin"]),
    ("config", &["crate::resolve", "crate::route", "openidea_plugin"]),
    ("resolve", &["crate::route", "openidea_plugin"]),
    ("route", &["crate::state", "openidea_plugin"]),
];

fn src_dir(parts: &[&str]) -> PathBuf {
    let mut path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for part in parts {
        path.push(part);
    }
    path
}

/// The `.rs` files of one directory: its modules, or the crate's own top level.
fn files(dir: &str) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(if dir.is_empty() { src_dir(&[]) } else { src_dir(&[dir]) }) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            (name, text)
        })
        .collect()
}

#[test]
fn a_layer_never_reaches_up() {
    for (dir, banned) in BOUNDS {
        for (file, text) in files(dir) {
            for word in *banned {
                assert!(!text.contains(word), "src/{dir}/{file} names {word}: that layer sits above this one");
            }
        }
    }
}

#[test]
fn only_the_host_end_needs_the_ide() {
    // A file added to this list means the boundary moved: worth a deliberate look, not a reflex.
    // `apifox.rs` is the second host end: the upload asks the user and calls the network, and nothing
    // under it (`openapi`, `route`, …) may. `mapping.rs` is the third: the answers are a project file,
    // so reading and writing them is a host call — `apifox` is the only one above it.
    // `view.rs` is the fourth: the table is a surface of the IDE, so it renders what the file holds and
    // hands the edits back; only `lib.rs` drives it.
    // `remote.rs` is the fifth: the per-repository memory lives in the IDE's store and reads the Git
    // remote, so it is a host call too — and still only `apifox` reaches it.
    // `export.rs` is the sixth: the export asks the save dialog and writes the chosen file, the same
    // two host calls `mapping` makes, for whoever wants the document without an Apifox project.
    // `results.rs` is the seventh: the other table is a surface too, so it renders the rows an upload
    // handed it — and reads nothing, since the counters came out of Apifox's answer.
    // `agent.rs` is the eighth: the two tools an AI calls are a surface of the IDE as well, and the
    // upload they run is the one `apifox` already owns — asked through the project's own answers, since
    // a call from outside the window has no dialog to put a question in.
    let host_end = [
        "agent.rs",
        "apifox.rs",
        "export.rs",
        "lib.rs",
        "mapping.rs",
        "remote.rs",
        "results.rs",
        "state.rs",
        "view.rs",
    ];
    let mut talking = files("")
        .into_iter()
        .filter(|(_, text)| text.contains("openidea_plugin"))
        .map(|(file, _)| file)
        .collect::<Vec<_>>();
    talking.sort();
    assert_eq!(talking, host_end, "openidea_plugin is used outside the host end");
}
