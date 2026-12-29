//! Project reading: which file declares a type, what a written name means, what the rules say.
//!
//! The layer is host-free. A scan hands it something implementing [`Sources`] — the workbench's
//! file listing in the plugin entry, a map in tests — and everything below works on that alone.
//!
//! - [`index`]: the tree parsed once, with the name tables built from it.
//! - [`classes`]: a written type name resolved to a project type (imports, package, nested, built-ins).
//! - [`constexpr`]: annotation text folded when it names a `static final` constant.
//! - [`config`]: the rules files and the `application.yml` values their placeholders refer to.

pub mod classes;
pub mod config;
pub mod constexpr;
pub mod index;

pub use classes::{Classes, Decl, Resolution, Via, scalar};
pub use config::{Config, Expanded};
pub use constexpr::Folder;
pub use index::{Index, TypeRef};

/// The files a scan can see. Paths are project-relative and `/`-separated, the same strings the
/// host reports and the rules files scope against.
pub trait Sources {
    /// Every readable path under the project, sources and resources alike.
    fn paths(&self) -> Vec<String>;
    /// File text, `None` when the file is gone or unreadable.
    fn read(&self, path: &str) -> Option<String>;
    /// Text for a batch of paths, in the order asked, one `None` for each that cannot be read.
    /// A host that can read many files in one call overrides this: a scan is thousands of reads, and
    /// the round trips cost more than the parsing does. The default is the loop it saves.
    fn read_many(&self, paths: &[&str]) -> Vec<Option<String>> {
        paths.iter().map(|path| self.read(path)).collect()
    }
}

/// A project held in memory: the fixtures under `samples/`, and every test in this crate.
#[derive(Clone, Debug, Default)]
pub struct MemorySources {
    files: Vec<(String, String)>,
}

impl MemorySources {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file, keeping the order the caller wrote them in.
    pub fn add(&mut self, path: &str, text: &str) -> &mut Self {
        if !self.files.iter().any(|(p, _)| p == path) {
            self.files.push((path.to_string(), text.to_string()));
        }
        self
    }

    pub fn files(&self) -> &[(String, String)] {
        &self.files
    }
}

impl Sources for MemorySources {
    fn paths(&self) -> Vec<String> {
        self.files.iter().map(|(p, _)| p.clone()).collect()
    }

    fn read(&self, path: &str) -> Option<String> {
        self.files.iter().find(|(p, _)| p == path).map(|(_, t)| t.clone())
    }
}

/// Whether a path is source this plugin reads.
pub fn is_source(path: &str) -> bool {
    source_lang(path).is_some()
}

/// The grammar a path needs.
pub fn source_lang(path: &str) -> Option<bool> {
    if path.ends_with(".java") {
        Some(false)
    } else if path.ends_with(".kt") || path.ends_with(".kts") {
        Some(true)
    } else {
        None
    }
}

/// A path's directory, with a trailing `/` — what a rules file scopes its rules to.
pub fn dir_of(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[..i + 1].to_string(),
        None => String::new(),
    }
}

/// The module a path belongs to: everything above its `src/` source root, which is how a Maven or
/// Gradle module reads — including a nested one (`common/common-all/src/main/java/…` is
/// `common/common-all`). A file at the project root belongs to no module: `""`, and so does one under
/// a root `src/`. A file beside a source root cannot say how deep its module goes, so it answers with
/// its first segment. The name is what a rules file, a config value and the Apifox mapping address a
/// module by.
pub fn module_of(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    match segments.iter().skip(1).position(|s| *s == "src") {
        Some(at) => segments[..at + 1].join("/"),
        // Not under a source root: a file beside one module's own build file belongs to that module.
        None if segments.first().is_some_and(|s| *s == "src") => String::new(),
        None if segments.len() > 1 => segments[0].to_string(),
        None => String::new(),
    }
}

/// Build and package output: never worth parsing, whatever listed it.
pub fn is_build_output(path: &str) -> bool {
    ["/target/", "/build/", "/.git/", "/node_modules/", "/.gradle/", "/out/"].iter().any(|part| path.contains(part))
        || path.starts_with("target/")
        || path.starts_with("build/")
}
