//! What the project says about itself: the rules files, and the Spring config they refer to.
//!
//! Two kinds of file are read off the tree, in every module: the rules files
//! (`.apifox-helper.properties`, `.code2api.properties`) and the Spring config (`application.yml`,
//! `application.yaml`, `application.properties` and the `bootstrap.*` twins). The rules box on the
//! settings page joins them as one more compatible file, spoken at the root scope and loaded before
//! anything off disk, so a team's own file keeps the last word. Spring config is only
//! needed to answer the `${…}` placeholders a rules value writes, so a small indent reader is enough
//! — no YAML crate — and a profile-specific file is read only when `spring.profiles.active` names it,
//! the way Spring does.

use std::collections::HashMap;

use super::{Sources, dir_of, module_of};
use crate::config::{Features, Prefs, Rule, RuleBook, is_native, is_rules_file};
use crate::lang::issue::Issue;

/// `${server.servlet.context-path}` and its Spring Boot 1.x spelling.
const CONTEXT_PATH: &[&str] = &["server.servlet.context-path", "server.context-path"];

/// How much of the settings page's rules text is read. A whole file pasted in by mistake is a
/// mistake, and one more line than that is not worth a scan that never finishes.
const GLOBAL_RULES_LINES: usize = 500;

/// A rules value with its placeholders answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expanded {
    pub text: String,
    /// Names no config file answered. The `${name}` stays in `text` so a report can show it.
    pub unresolved: Vec<String>,
}

impl Expanded {
    /// Whether the value can be used as written: no placeholder left in it.
    pub fn is_complete(&self) -> bool {
        self.unresolved.is_empty()
    }
}

/// The project's configuration, loaded once per scan.
#[derive(Debug, Default)]
pub struct Config {
    /// The rules of every rules file, each scoped to the directory its file sat in.
    pub book: RuleBook,
    /// Which annotation families the scan reads, from the settings page.
    pub features: Features,
    /// Lines the engine could not read, prefixed with the file they came from.
    pub issues: Vec<Issue>,
    /// module → flat property → value. The project root is module `""`.
    values: HashMap<String, HashMap<String, String>>,
    /// Files that were read, for the summary.
    pub files: Vec<String>,
}

impl Config {
    /// Reads every rules and config file the project offers. Nothing here fails a scan: an
    /// unreadable file costs an issue, and an unknown placeholder costs an [`Expanded::unresolved`] name.
    pub fn load(src: &dyn Sources) -> Self {
        Self::load_with(src, &Prefs::default())
    }

    /// The same, with the settings page answered: the scan runs on its switches, and on its rules.
    pub fn load_with(src: &dyn Sources, prefs: &Prefs) -> Self {
        let mut me = Config { features: Features::of(prefs), ..Config::default() };
        let paths = src.paths();
        let owned: Vec<&str> = paths.iter().map(|p| p.as_str()).filter(|p| !super::is_build_output(p)).collect();
        let configs: Vec<&str> = owned.iter().copied().filter(|p| is_spring_config(file_name(p))).collect();

        // Base config first, so a profile's override and the rules files both see it.
        for path in configs.iter().filter(|p| !is_profile_config(file_name(p))) {
            me.read_config(src, path);
        }
        for path in configs.iter().filter(|p| is_profile_config(file_name(p))) {
            let module = module_of(path);
            if me.active_profiles(&module).contains(&profile_of(file_name(path))) {
                me.read_config(src, path);
            }
        }

        // The settings page speaks first, at the root scope, so every project file loaded below
        // overrules it the way it overrules its own neighbours.
        me.load_global(prefs.rules());

        for path in &owned {
            let name = file_name(path);
            if !is_rules_file(name) {
                continue;
            }
            let Some(text) = src.read(path) else { continue };
            me.note_file(path);
            for issue in me.book.load(&text, &rules_base(path), is_native(name)) {
                me.issues.push(Issue::new(issue.line, issue.col, issue.rule, format!("{path}: {}", issue.message)));
            }
        }

        // A rules file may out-specify the page, the way it out-specifies every other file.
        if let Some(depth) = me.book.option("max.deep", "").and_then(|raw| Features::depth(&raw)) {
            me.features.max_deep = depth;
        }

        // Files the rules ask for beyond the ones Spring itself would read.
        let mut extra = Vec::new();
        for path in &owned {
            if !is_rules_file(file_name(path)) {
                continue;
            }
            for value in me.book.additional(path) {
                extra.push((module_of(path), dir_of(path), value));
            }
        }
        for (module, base, value) in extra {
            let text = me.expand(&module, &value).text;
            let candidates = [text.clone(), format!("{module}/{text}"), format!("{base}{text}")];
            let found = candidates.iter().find_map(|c| owned.iter().find(|p| **p == c.as_str())).copied();
            match found {
                Some(path) => me.read_config(src, path),
                None => me.issues.push(Issue::new(
                    0,
                    0,
                    "config.file",
                    format!("{base}: {value} does not name a file in the project"),
                )),
            }
        }
        me
    }

    /// The rules text typed into the settings page: the same engine, read at the root scope, and
    /// loaded before the project's own files so those win.
    fn load_global(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let mut kept = String::new();
        let mut lines = 0usize;
        for line in text.lines() {
            if lines == GLOBAL_RULES_LINES {
                break;
            }
            kept.push_str(line);
            kept.push('\n');
            lines += 1;
        }
        if lines == GLOBAL_RULES_LINES {
            self.issues.push(Issue::new(
                0,
                0,
                "config.lines",
                format!("设置页自定义规则：超过 {GLOBAL_RULES_LINES} 行，只读前 {GLOBAL_RULES_LINES} 行"),
            ));
        }
        for issue in self.book.load(&kept, "", false) {
            self.issues.push(Issue::new(
                issue.line,
                issue.col,
                issue.rule,
                format!("设置页自定义规则：{}", issue.message),
            ));
        }
    }

    fn read_config(&mut self, src: &dyn Sources, path: &str) {
        let Some(text) = src.read(path) else {
            return;
        };
        self.note_file(path);
        let pairs = if path.ends_with(".properties") { flat_properties(&text) } else { flat_yaml(&text) };
        let into = self.values.entry(module_of(path)).or_default();
        for (key, value) in pairs {
            into.insert(key, value);
        }
    }

    fn note_file(&mut self, path: &str) {
        if !self.files.iter().any(|f| f == path) {
            self.files.push(path.to_string());
        }
    }

    /// A property as Spring sees it for a file of this module: the module wins over the root.
    pub fn value(&self, module: &str, key: &str) -> Option<String> {
        self.values
            .get(module)
            .and_then(|m| m.get(key))
            .or_else(|| self.values.get("").and_then(|m| m.get(key)))
            .cloned()
    }

    /// Every property a module reads, sorted, for a report or the Details pane.
    pub fn properties(&self, module: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .values
            .get(module)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        if let Some(root) = self.values.get("").filter(|_| !module.is_empty()) {
            for (key, value) in root {
                if !out.iter().any(|(have, _)| have == key) {
                    out.push((key.clone(), value.clone()));
                }
            }
        }
        out.sort();
        out
    }

    /// The profiles a module runs with, as its own config reports them.
    pub fn active_profiles(&self, module: &str) -> Vec<String> {
        let raw = ["spring.profiles.active", "spring.profiles.default"]
            .iter()
            .find_map(|key| self.value(module, key))
            .unwrap_or_default();
        raw.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()).map(|p| p.to_string()).collect()
    }

    /// Answers `${…}` from this module's config. Built-ins: `module_path`, `project_path`.
    pub fn expand(&self, module: &str, text: &str) -> Expanded {
        let mut unresolved = Vec::new();
        let out = self.walk(module, text, 0, &mut unresolved);
        Expanded { text: out, unresolved }
    }

    fn walk(&self, module: &str, text: &str, depth: usize, unresolved: &mut Vec<String>) -> String {
        let Some(start) = text.find("${") else {
            return text.to_string();
        };
        let mut out = text[..start].to_string();
        let body = &text[start + 2..];
        let Some(end) = close_of(body) else {
            out.push_str(&text[start..]);
            return out;
        };
        let key = &body[..end];
        let rest = &body[end + 1..];
        let (name, default) = match key.split_once(':') {
            Some((n, d)) => (n, Some(d)),
            None => (key, None),
        };
        let value = self.lookup(module, name).or_else(|| default.map(str::to_string));
        match value {
            // An answer may itself hold a placeholder; the depth keeps a cycle from looping.
            Some(v) if depth < 5 => out.push_str(&self.walk(module, &v, depth + 1, unresolved)),
            Some(v) => out.push_str(&v),
            None => {
                out.push_str(&format!("${{{key}}}"));
                if !unresolved.iter().any(|u| u == name) {
                    unresolved.push(name.to_string());
                }
            }
        }
        out.push_str(&self.walk(module, rest, depth, unresolved));
        out
    }

    fn lookup(&self, module: &str, name: &str) -> Option<String> {
        match name {
            "module_path" => return Some(module.to_string()),
            "project_path" | "project.dir" => return Some(String::new()),
            _ => {}
        }
        self.value(module, name)
    }

    /// `class.prefix.path` for a file, with its placeholders answered. Asking counts as using the
    /// rule, so a prefix line that matches no scanned file still shows up as dead.
    pub fn prefix_path(&mut self, path: &str) -> Option<Expanded> {
        let raw = self.book.prefix_path(path)?;
        Some(self.expand(&module_of(path), &raw))
    }

    /// The module's `server.servlet.context-path`, when its config declares one.
    pub fn context_path(&self, module: &str) -> Option<Expanded> {
        let raw = CONTEXT_PATH.iter().find_map(|key| self.value(module, key))?;
        let expanded = self.expand(module, &raw);
        (!expanded.text.is_empty() && expanded.text != "/").then_some(expanded)
    }

    /// Documented keys the engine reads but does not act on, so the UI can say so.
    pub fn notes(&self) -> Vec<&Rule> {
        self.book.notes()
    }
}

/// Whether a file name is Spring configuration whose values a placeholder may name.
pub fn is_spring_config(name: &str) -> bool {
    let stem = name.trim_end_matches(".yml").trim_end_matches(".yaml").trim_end_matches(".properties");
    stem == "application"
        || stem == "bootstrap"
        || (stem.starts_with("application-") && stem != "application-")
        || (stem.starts_with("bootstrap-") && stem != "bootstrap-")
}

/// Whether a config file only applies to one profile.
pub fn is_profile_config(name: &str) -> bool {
    let stem = name.trim_end_matches(".yml").trim_end_matches(".yaml").trim_end_matches(".properties");
    stem.split_once('-').is_some_and(|(_, p)| !p.is_empty())
        && (stem.starts_with("application") || stem.starts_with("bootstrap"))
}

/// The profile a config file names: `application-dev.yml` → `dev`.
pub fn profile_of(name: &str) -> String {
    let stem = name.trim_end_matches(".yml").trim_end_matches(".yaml").trim_end_matches(".properties");
    stem.split_once('-').map(|(_, p)| p.to_string()).unwrap_or_default()
}

/// The directory a rules file speaks for: its module. A file read from `src/main/resources` is on
/// every class in that module, so its rules cover the module rather than the folder it sits in.
fn rules_base(path: &str) -> String {
    let dir = dir_of(path);
    if dir.starts_with("src/") {
        return String::new();
    }
    match dir.find("/src/") {
        Some(i) => format!("{}/", &dir[..i]),
        None => dir,
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `server:\n  servlet:\n    context-path: /api` → `[("server.servlet.context-path", "/api")]`.
///
/// Only the keys and scalars a placeholder needs: list items, block text and anchors are skipped.
pub fn flat_yaml(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    for raw in text.lines() {
        let line = trim_comment(raw.trim_end());
        let body = line.trim_start();
        if body.is_empty() {
            continue;
        }
        if body == "---" || body == "..." {
            stack.clear();
            continue;
        }
        let indent = line.len() - body.len();
        if body.starts_with('-') {
            continue;
        }
        let Some((key, value)) = body.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        while stack.last().is_some_and(|(i, _)| *i >= indent) {
            stack.pop();
        }
        if value.is_empty() || matches!(value, "|" | ">" | "|-" | "|+" | ">-" | ">+") {
            stack.push((indent, key.to_string()));
            continue;
        }
        let mut path: Vec<&str> = stack.iter().map(|(_, k)| k.as_str()).collect();
        path.push(key);
        out.push((path.join("."), scalar(value)));
    }
    out
}

/// `server.port=8080`, with `\` continuations joined.
pub fn flat_properties(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pending = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        let (line, more) = match line.strip_suffix('\\') {
            Some(rest) => (rest, true),
            None => (line, false),
        };
        if pending.is_empty() && (line.is_empty() || line.starts_with('#') || line.starts_with('!')) {
            continue;
        }
        pending.push_str(line.trim());
        if more {
            continue;
        }
        let done = std::mem::take(&mut pending);
        if let Some((key, value)) = done.split_once(['=', ':']) {
            out.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

/// A YAML comment starts at the beginning of a line or after a space, so `a: b#c` keeps `b#c`.
fn trim_comment(line: &str) -> &str {
    match line.find('#') {
        Some(0) => "",
        Some(i) if matches!(line.as_bytes().get(i - 1), Some(b' ') | Some(b'\t')) => line[..i].trim_end(),
        _ => line,
    }
}

/// A scalar with its quoting removed.
fn scalar(value: &str) -> String {
    let v = value.trim();
    if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) {
        return v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\");
    }
    v.to_string()
}

/// Index of the `}` that closes a placeholder, given the text after its `${`.
fn close_of(body: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut i = 0;
    while i < body.len() {
        if body[i..].starts_with("${") {
            depth += 1;
            i += 2;
            continue;
        }
        if body.as_bytes()[i] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Site;
    use crate::config::What;
    use crate::resolve::MemorySources;

    fn project() -> MemorySources {
        let mut src = MemorySources::new();
        src.add(
            "eairp-order/.apifox-helper.properties",
            "class.prefix.path=${server.servlet.context-path}\nproperties.additional=${module_path}/src/main/resources/application-dev.yml\n",
        );
        src.add(
            "eairp-order/src/main/resources/application.yml",
            "# 网关\nserver:\n  port: 8080\n  servlet:\n    context-path: /order # 前缀\nspring:\n  profiles:\n    active: dev\n  datasource:\n    url: jdbc:mysql://127.0.0.1:3306/eairp\n",
        );
        src.add(
            "eairp-order/src/main/resources/application-dev.yml",
            "server:\n  servlet:\n    context-path: /order-dev\n",
        );
        src.add("eairp-user/src/main/resources/application.yml", "server:\n  servlet:\n    context-path: /user\n");
        src.add("eairp-user/.code2api.properties", "ignore.field=traceId\n");
        src.add("application.yml", "project:\n  name: demo\n");
        src.add("eairp-order/pom.xml", "<project/>");
        src
    }

    #[test]
    fn placeholders_reach_the_value_they_name() {
        let src = project();
        let mut cfg = Config::load(&src);
        // Three base configs, one active profile file, two rules files; the additional file is a repeat.
        assert_eq!(cfg.files.len(), 6, "{:?}", cfg.files);
        assert!(cfg.issues.is_empty(), "{:?}", cfg.issues);
        let order = "eairp-order";
        assert_eq!(cfg.value(order, "server.port").as_deref(), Some("8080"));
        assert_eq!(cfg.value(order, "project.name").as_deref(), Some("demo"), "the root is a fallback");
        assert_eq!(
            cfg.value(order, "spring.datasource.url").as_deref(),
            Some("jdbc:mysql://127.0.0.1:3306/eairp"),
            "a colon inside a value stays in it"
        );
        assert_eq!(
            cfg.value(order, "server.servlet.context-path").as_deref(),
            Some("/order-dev"),
            "the active profile's file overrides the base"
        );
        let prefix = cfg.prefix_path(&format!("{order}/src/main/java/A.java")).unwrap();
        assert_eq!((prefix.text.as_str(), prefix.unresolved.as_slice()), ("/order-dev", &[][..]));
        assert_eq!(cfg.context_path("eairp-user").unwrap().text, "/user");
        assert_eq!(cfg.context_path("nowhere"), None);
        assert!(cfg.properties(order).first().unwrap().0 < cfg.properties(order).last().unwrap().0);
    }

    #[test]
    fn scopes_and_modules_stay_apart() {
        let src = project();
        let mut cfg = Config::load(&src);
        assert!(
            cfg.book.is_ignored(
                What::Field,
                &Site::new("eairp-user/src/main/java/B.java", "com.x.Req", "traceId", &[]),
                false
            ),
            "the native file in that module still reads"
        );
        assert!(
            !cfg.book.is_ignored(
                What::Field,
                &Site::new("eairp-order/src/main/java/A.java", "com.x.Req", "traceId", &[]),
                false
            ),
            "and not one segment over"
        );
    }

    #[test]
    fn a_missing_placeholder_is_reported_not_invented() {
        let mut src = MemorySources::new();
        src.add("m/.code2api.properties", "class.prefix.path=${gateway.prefix}/api\n");
        src.add(
            "m/src/main/resources/application.properties",
            "server.servlet.context-path=/m\nspring.profiles.active=prod\n",
        );
        let mut cfg = Config::load(&src);
        let prefix = cfg.prefix_path("m/src/main/java/A.java").unwrap();
        assert_eq!(
            (prefix.text.as_str(), prefix.unresolved.as_slice()),
            ("${gateway.prefix}/api", &["gateway.prefix".to_string()][..])
        );
        assert!(!prefix.is_complete());
        assert_eq!(cfg.active_profiles("m"), vec!["prod".to_string()]);
        assert_eq!(cfg.value("m", "server.servlet.context-path").as_deref(), Some("/m"));
    }

    #[test]
    fn an_additional_file_that_is_not_there_costs_one_issue() {
        let mut src = MemorySources::new();
        src.add("m/.code2api.properties", "properties.additional=${module_path}/extra.yml\n");
        src.add("m/extra.yml", "server:\n  servlet:\n    context-path: /extra\n");
        let cfg = Config::load(&src);
        assert_eq!(cfg.value("m", "server.servlet.context-path").as_deref(), Some("/extra"));

        let mut src = MemorySources::new();
        src.add("m/.code2api.properties", "properties.additional=nope.yml\nignore.field=remark\n");
        let cfg = Config::load(&src);
        assert_eq!(cfg.issues.len(), 1, "{:?}", cfg.issues);
        assert_eq!(cfg.issues[0].rule, "config.file");
        assert!(cfg.issues[0].message.contains("nope.yml"));
    }

    #[test]
    fn the_readers_take_what_a_placeholder_needs() {
        let pairs =
            flat_yaml("a: 1\nb:\n  c: \"x: y\"\n  d: |\n    block\ne: 3\nlist:\n  - one\nf: 2 # note\n---\ng: true\n");
        let got: HashMap<String, String> = pairs.into_iter().collect();
        assert_eq!(got["a"], "1");
        assert_eq!(got["b.c"], "x: y", "quotes come off, a colon inside stays");
        assert!(!got.contains_key("b.d.block"), "block text is not a key");
        assert_eq!(got["e"], "3", "the key after a block is back at its own level");
        assert_eq!(got["g"], "true", "a new document keeps reading");
        assert!(!got.contains_key("list"));
        let props = flat_properties("a = 1\nb = 2 \\\n  +3\nc: x=y\n# comment\n");
        assert_eq!(
            props,
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "2+3".to_string()),
                ("c".to_string(), "x=y".to_string())
            ]
        );
    }

    #[test]
    fn nested_placeholders_and_defaults() {
        let mut src = MemorySources::new();
        src.add(
            "m/src/main/resources/application.yml",
            "a: ${b}\nb: value\nc: ${missing:${b}}\nd: ${other:fallback}\ne: ${a}\n",
        );
        let cfg = Config::load(&src);
        assert_eq!(cfg.expand("m", "${a}").text, "value");
        assert_eq!(cfg.expand("m", "${e}").text, "value", "a chain of two answers");
        assert_eq!(cfg.expand("m", "${c}").text, "value");
        assert_eq!(cfg.expand("m", "${d}").text, "fallback");
        let e = cfg.expand("m", "${z}/${module_path}/x");
        assert_eq!((e.text.as_str(), e.unresolved.as_slice()), ("${z}/m/x", &["z".to_string()][..]));
    }

    #[test]
    fn config_file_names_are_recognised() {
        assert!(is_spring_config("application.yml"));
        assert!(is_spring_config("bootstrap.properties"));
        assert!(is_spring_config("application-dev.yaml"));
        assert!(!is_spring_config("applicationContext.xml"));
        assert!(!is_spring_config("banner.txt"));
        assert!(is_profile_config("application-prod.yml"));
        assert!(!is_profile_config("application.yml"));
        assert_eq!(profile_of("bootstrap-test.properties"), "test");
    }
}
