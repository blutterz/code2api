//! The tree parsed once: path → model, plus the name tables a resolver walks.
//!
//! The index owns the models, so anything handed back borrows the index and dies with it. It is
//! built per scan (the workbench caches it per root and generation); building never fails — a file
//! that cannot be read or is too big costs an [`Index::issues`] entry and nothing else.

use std::collections::HashMap;

use super::{Sources, source_lang};
use crate::lang::FileModel;
use crate::lang::issue::Issue;
use crate::lang::jvm::{ClassDecl, ClassKind};
use crate::lang::parser::parse;

/// Anything bigger is generated or vendored code; parsing it would cost the scan its budget.
const MAX_BYTES: usize = 512 * 1024;

/// One declared type, named the way the index names things.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeRef {
    /// File declaring it, project-relative.
    pub path: String,
    /// `com.acme.user.dto.User`, or `User.Inner` in the default package.
    pub fqn: String,
    /// Last segment, what source writes.
    pub simple: String,
    /// Chain of names from the file down: `["Order", "Item"]`.
    pub chain: Vec<String>,
    pub kind: ClassKind,
    pub line: u32,
}

/// What a scan parsed, and how to find a type in it.
#[derive(Debug, Default)]
pub struct Index {
    models: HashMap<String, FileModel>,
    order: Vec<String>,
    types: Vec<TypeRef>,
    by_fqn: HashMap<String, usize>,
    by_simple: HashMap<String, Vec<usize>>,
    /// Files skipped, with the reason. Parsing problems live on each model instead.
    pub issues: Vec<Issue>,
}

impl Index {
    /// Sources read between two words to the caller: often enough that a call which began a task
    /// keeps its budget, rare enough that the status bar does not flicker.
    pub const WATCH: usize = 120;
    /// Bytes read between two words, whichever limit comes first. A parse costs roughly what the
    /// source in front of it weighs, so a folder of a few huge files needs the same keep-alive as a
    /// thousand small ones — and would never reach a count on its own.
    pub const WATCH_BYTES: usize = 1024 * 1024;
    /// Paths handed to one `Sources::read_many`. A host takes at most 512 at a time; the smaller
    /// number leaves room for the same call's 16 MiB of text on a project of unusually fat files.
    pub const READ_BATCH: usize = 256;

    /// Parses the listed source paths; every other path is ignored rather than an error. Build
    /// output is skipped, so a caller may hand the whole tree.
    pub fn scan(src: &dyn Sources, paths: &[String]) -> Self {
        Self::watched(src, paths, &mut |_, _| {})
    }

    /// Parses every source the project offers.
    pub fn scan_all(src: &dyn Sources) -> Self {
        let paths = src.paths();
        Self::scan(src, &paths)
    }

    /// As [`Index::scan`], telling the caller how far it got after every [`Index::WATCH`] sources or
    /// [`Index::WATCH_BYTES`] bytes. Reading a project of a few thousand files costs more CPU than one
    /// bare host call is budgeted for, and the host hands out the rest only to a call that keeps
    /// saying it is alive: this is where a scan learns it might need that, without the parser layers
    /// knowing what a host is.
    pub fn watched(src: &dyn Sources, paths: &[String], progress: &mut dyn FnMut(usize, usize)) -> Self {
        let mut me = Index::default();
        let (mut read, mut bytes, mut said, mut spoken) = (0usize, 0usize, 0usize, 0usize);
        let wanted: Vec<&str> = paths
            .iter()
            .map(String::as_str)
            .filter(|p| !super::is_build_output(p) && source_lang(p).is_some())
            .collect();
        for batch in wanted.chunks(Self::READ_BATCH) {
            for (path, text) in batch.iter().zip(src.read_many(batch)) {
                let Some(text) = text else { continue };
                let Some(kotlin) = source_lang(path) else { continue };
                if text.len() > MAX_BYTES {
                    me.issues.push(Issue::new(0, 0, "index.size", format!("{path}: skipped, {} bytes", text.len())));
                    continue;
                }
                let model = parse(path, &text, kotlin);
                me.insert(model);
                read += 1;
                bytes += text.len();
                if read - said >= Self::WATCH || bytes - spoken >= Self::WATCH_BYTES {
                    (said, spoken) = (read, bytes);
                    progress(read, bytes);
                }
            }
        }
        if said != read {
            progress(read, bytes);
        }
        me
    }

    /// As [`Index::scan_all`], reporting as it reads.
    pub fn scan_all_watched(src: &dyn Sources, progress: &mut dyn FnMut(usize, usize)) -> Self {
        let paths = src.paths();
        Self::watched(src, &paths, progress)
    }

    /// Adds one parsed file and every type it declares.
    pub fn insert(&mut self, model: FileModel) {
        let path = model.path.clone();
        let package = model.package.clone();
        let mut found = Vec::new();
        for class in &model.classes {
            walk(&path, &package, class, &mut Vec::new(), &mut found);
        }
        for t in found {
            let at = self.types.len();
            self.by_fqn.entry(t.fqn.clone()).or_insert(at);
            self.by_simple.entry(t.simple.clone()).or_default().push(at);
            self.types.push(t);
        }
        if self.models.insert(path.clone(), model).is_none() {
            self.order.push(path);
        }
    }

    pub fn model(&self, path: &str) -> Option<&FileModel> {
        self.models.get(path)
    }

    /// The models in the order they were read, so reports are stable.
    pub fn models(&self) -> impl Iterator<Item = &FileModel> {
        self.order.iter().filter_map(|p| self.models.get(p))
    }

    pub fn types(&self) -> &[TypeRef] {
        &self.types
    }

    /// The type with this fully qualified name, if the project declares one.
    pub fn type_of(&self, fqn: &str) -> Option<&TypeRef> {
        self.by_fqn.get(fqn).map(|i| &self.types[*i])
    }

    /// Types whose declared name is this one, across the whole project.
    pub fn by_name(&self, simple: &str) -> impl Iterator<Item = &TypeRef> {
        const NONE: &[usize] = &[];
        let ids = self.by_simple.get(simple).map(|v| v.as_slice()).unwrap_or(NONE);
        ids.iter().map(move |i| &self.types[*i])
    }

    /// Types declared in this package, nested types included.
    pub fn in_package(&self, package: &str) -> impl Iterator<Item = &TypeRef> {
        self.types.iter().filter(move |t| self.package_of(&t.path) == package)
    }

    /// The package a file declares, `""` when the file is unknown or has none.
    pub fn package_of(&self, path: &str) -> &str {
        self.models.get(path).map(|m| m.package.as_str()).unwrap_or("")
    }

    /// The declaration behind a [`TypeRef`].
    pub fn decl(&self, t: &TypeRef) -> Option<&ClassDecl> {
        let model = self.models.get(&t.path)?;
        let head = t.chain.first()?;
        let mut cur: &ClassDecl = model.classes.iter().find(|c| c.name == *head)?;
        for name in &t.chain[1..] {
            cur = cur.nested.iter().find(|c| c.name == *name)?;
        }
        Some(cur)
    }

    pub fn file(&self, t: &TypeRef) -> Option<&FileModel> {
        self.models.get(&t.path)
    }

    pub fn decl_of(&self, fqn: &str) -> Option<&ClassDecl> {
        self.type_of(fqn).and_then(|t| self.decl(t))
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

/// Package plus type chain: the name a written type is matched against.
pub fn qualified(package: &str, chain: &[String]) -> String {
    let mut fqn = package.to_string();
    for name in chain {
        if !fqn.is_empty() {
            fqn.push('.');
        }
        fqn.push_str(name);
    }
    fqn
}

fn walk(path: &str, package: &str, class: &ClassDecl, chain: &mut Vec<String>, out: &mut Vec<TypeRef>) {
    chain.push(class.name.clone());
    out.push(TypeRef {
        path: path.to_string(),
        fqn: qualified(package, chain),
        simple: class.name.clone(),
        chain: chain.clone(),
        kind: class.kind,
        line: class.line,
    });
    for nested in &class.nested {
        walk(path, package, nested, chain, out);
    }
    chain.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::MemorySources;

    fn tree() -> MemorySources {
        let mut src = MemorySources::new();
        src.add(
            "core/src/main/java/com/acme/Order.java",
            "package com.acme;\nimport com.acme.user.User;\npublic class Order { User buyer; Item line;\n\
             public static class Item { long id; } }",
        );
        src.add(
            "core/src/main/java/com/acme/user/User.kt",
            "package com.acme.user\nclass User(val id: Long, val name: String)",
        );
        src.add("core/src/main/resources/application.yml", "server:\n  port: 8080\n");
        src.add("core/target/generated/Big.java", "package gen;\nclass Big {}");
        src
    }

    #[test]
    fn nested_types_are_reachable_by_both_names() {
        let index = Index::scan_all(&tree());
        assert_eq!(index.len(), 2, "only sources are parsed");
        let outer = index.type_of("com.acme.Order").unwrap();
        assert_eq!(outer.simple, "Order");
        let nested = index.type_of("com.acme.Order.Item").expect("nested fqn");
        assert_eq!(nested.chain, vec!["Order".to_string(), "Item".to_string()]);
        let decl = index.decl(nested).unwrap();
        assert_eq!(decl.props().count(), 1, "the nested class has its own fields");
        assert_eq!(index.by_name("Item").count(), 1);
        assert_eq!(index.by_name("User").count(), 1);
        assert_eq!(index.in_package("com.acme.user").count(), 1);
    }

    #[test]
    fn a_file_keeps_its_own_model() {
        let index = Index::scan_all(&tree());
        let file = index.model("core/src/main/java/com/acme/Order.java").unwrap();
        assert_eq!(file.package, "com.acme");
        assert_eq!(file.get_import("User").unwrap().path, "com.acme.user.User");
        assert!(index.model("core/src/main/resources/application.yml").is_none());
        let kotlin = index.model("core/src/main/java/com/acme/user/User.kt").unwrap();
        assert!(kotlin.kotlin);
    }

    #[test]
    fn a_wide_project_hears_from_the_scan_as_it_reads() {
        let mut src = MemorySources::new();
        for at in 0..300 {
            src.add(&format!("core/src/main/java/com/acme/C{at}.java"), "package com.acme;\nclass C {}");
        }
        let mut seen = Vec::new();
        let index = Index::scan_all_watched(&src, &mut |files, bytes| seen.push((files, bytes)));
        assert_eq!(index.len(), 300);
        assert_eq!(seen.iter().map(|(f, _)| *f).collect::<Vec<_>>(), vec![120, 240, 300], "one word per chunk");
    }

    #[test]
    fn a_few_huge_files_are_a_wide_project_too() {
        let mut src = MemorySources::new();
        for at in 0..4 {
            src.add(&format!("core/src/main/java/com/acme/Big{at}.java"), &big_file(at));
        }
        let mut seen = Vec::new();
        let index = Index::scan_all_watched(&src, &mut |files, bytes| seen.push((files, bytes)));
        assert_eq!(index.len(), 4, "all of them parsed");
        assert_eq!(seen, vec![(3, 1_080_096), (4, 1_440_128)], "the byte limit speaks long before 120 files do");
    }

    /// A source of 360_032 bytes: 20_000 field lines of exactly 18 bytes, a package line, the braces.
    /// Four of them are a megabyte and a half, which is the work a wide project costs.
    fn big_file(seed: usize) -> String {
        let mut out = format!("package com.acme;\nclass Big{seed} {{\n");
        for at in 0..20_000 {
            out.push_str(&format!("    long f{at:06};\n"));
        }
        out.push('}');
        out
    }

    #[test]
    fn a_scan_that_reports_reads_what_a_silent_one_reads() {
        let mut seen = Vec::new();
        let watched = Index::scan_all_watched(&tree(), &mut |files, bytes| seen.push((files, bytes)));
        let plain = Index::scan_all(&tree());
        assert_eq!(watched.len(), plain.len(), "the report changes nothing about what is parsed");
        assert_eq!(seen.len(), 1, "a small project is told about once, at the end");
        assert_eq!(seen[0].0, 2);
        assert!(seen[0].1 > 0, "and it says how much it read");
    }
}
