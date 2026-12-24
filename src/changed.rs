//! Which files this round touched, and on whose word.
//!
//! An agent finishing a contract change knows the paths it edited badly — it recites them from a
//! buffer it wrote an hour ago — so `upload_apifox` takes the selection from the project instead: name
//! the files, or ask for whatever the repository says is unfinished. The paths then come out of the
//! source, which is the one place they are written correctly.
//!
//! Three sources, none a substitute for another. Git sees tracked modifications only, so a controller
//! written ten minutes ago and never `git add`-ed is invisible to it. File times need a commit to
//! measure against and say nothing on a filesystem that does not track them. The agent's own list is
//! the sole source that covers a brand new file, and it is the one thing here that is a claim rather
//! than a fact. So each endpoint carries the source that placed it, and an upload of a circle nobody
//! can read is stopped rather than sent on a hunch.

use crate::route::Route;
use crate::state::Host;
use serde_json::Value;
use std::collections::BTreeSet;

/// How many distinct files their times are asked for. A scan covers five thousand sources; one stat
/// per controller is worth the call, one per file in a huge tree is not.
const STAT_LIMIT: usize = 1500;

/// The files this round touched, kept apart by who says so.
#[derive(Default)]
pub struct Touched {
    /// As the agent named them: project-relative, a directory standing for everything under it.
    named: Vec<String>,
    /// Uncommitted against HEAD, read out of the working tree's patch.
    git: Vec<String>,
    /// Written after the last commit was made.
    recent: Vec<String>,
    /// Why the git and time answers are missing, when they are — said, not swallowed.
    blocked: Option<String>,
    /// Files left unasked because the project's source list is past [`STAT_LIMIT`].
    past: usize,
}

impl Touched {
    /// The names the agent wrote, as the scan spells them.
    pub fn named(&self) -> Vec<String> {
        self.named.clone()
    }

    /// Which source placed this file, said as the strongest one that did: what the repository proves
    /// outranks what the agent claims about its own edits.
    pub fn why(&self, file: &str) -> Option<&'static str> {
        match self {
            _ if under(&self.git, file) => Some("git 未提交"),
            _ if under(&self.recent, file) => Some("上次提交之后动过"),
            _ if under(&self.named, file) => Some("你点名的文件"),
            _ => None,
        }
    }

    /// How many files each source named.
    pub fn words(&self) -> Value {
        serde_json::json!({ "git": self.git.len(), "recent": self.recent.len(), "named": self.named.len() })
    }

    /// The gap in the evidence, said once: without this an agent reads an empty circle as "nothing was
    /// changed" when the truth is "git could not be asked".
    pub fn said(&self) -> Option<String> {
        match (&self.blocked, self.past) {
            (None, 0) => None,
            (why, past) => {
                let mut out = Vec::new();
                if let Some(why) = why {
                    out.push(why.clone());
                }
                if past > 0 {
                    out.push(format!("工程里还有 {past} 个源文件没查时间，只看了前 {STAT_LIMIT} 个。"));
                }
                Some(out.join(" "))
            }
        }
    }
}

/// Whether `file` is one of `list`, or under one of its entries taken as a directory.
fn under(list: &[String], file: &str) -> bool {
    list.iter().any(|one| {
        file == one || (one.len() < file.len() && file.starts_with(one) && file[one.len()..].starts_with('/'))
    })
}

/// The agent's own list, as the scan spells it. A path outside the project is dropped rather than
/// resolved: `..` in a name an agent typed is a request to look elsewhere in the filesystem.
pub fn spell(host: &Host, given: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut kept, mut odd) = (Vec::new(), Vec::new());
    for one in given {
        let cut = one.trim().replace('\\', "/").trim_end_matches('/').to_string();
        if cut.is_empty() {
            continue;
        }
        let want = host.relative(&cut);
        if want.is_empty() || want.split('/').any(|part| part == "..") {
            odd.push(one.trim().to_string());
            continue;
        }
        if !host.has(&want) {
            odd.push(one.trim().to_string());
            continue;
        }
        if !kept.iter().any(|have| have == &want) {
            kept.push(want);
        }
    }
    (kept, odd)
}

/// What the repository has not committed, as project-relative paths. `Err` carries the words to say
/// back: a project outside git, a patch past the host's 4 MiB, a `vcs.read` nobody granted.
pub fn from_git(host: &Host) -> Result<Vec<String>, String> {
    let project = host.project();
    let patch = project.vcs_diff(None, None).map_err(|error| format!("git 的改动没读到：{error}"))?;
    let Some(patch) = patch else {
        return Err("这个工程不在 git 下，git 这一路圈不出东西".to_string());
    };
    let prefixes = prefixes(host.scope(), &project.vcs_roots().unwrap_or_default());
    let mut out: Vec<String> = Vec::new();
    for line in patch.lines() {
        // Only the b-side counts, so a rename arrives once under the name it now has and a deleted
        // file — whose line reads `+++ /dev/null` — never does.
        let Some(rest) = line.strip_prefix("+++ b/") else { continue };
        let path = quoted(rest.split('\t').next().unwrap_or(""));
        if path.is_empty() || out.contains(&path) {
            continue;
        }
        let cut = match prefixes.iter().find(|pre| path.starts_with(pre.as_str())) {
            Some(pre) => path[pre.len()..].to_string(),
            None => path,
        };
        if !cut.is_empty() {
            out.push(cut);
        }
    }
    Ok(out)
}

/// The prefix each repository's paths carry relative to the open project: nothing when the project is
/// the checkout, and the project's own depth when it sits inside a monorepo. Roots that do not contain
/// the project are left out, since their patch says nothing about this one.
fn prefixes(scope: &str, repository: &[String]) -> Vec<String> {
    let mut out: Vec<String> = repository
        .iter()
        .filter_map(|root| {
            let root = root.replace('\\', "/").trim_end_matches('/').to_string();
            match scope.strip_prefix(&root) {
                Some("") => Some(String::new()),
                Some(tail) => Some(format!("{}/", tail.trim_start_matches('/'))),
                None => None,
            }
        })
        .collect();
    // Longest first, so the innermost worktree of a nested repository wins.
    out.sort_by_key(|one| std::cmp::Reverse(one.len()));
    out.dedup();
    out
}

/// A patch path as git wrote it: quoted with octal escapes when the name is not plain ASCII, since
/// `core.quotepath` is on by default and a Chinese folder name arrives as `\344\270\255…`.
fn quoted(written: &str) -> String {
    let cut = written.trim();
    let Some(inner) = cut.strip_prefix('"').and_then(|one| one.strip_suffix('"')) else {
        return cut.to_string();
    };
    let bytes = inner.as_bytes();
    let mut raw: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            raw.push(bytes[at]);
            at += 1;
            continue;
        }
        match bytes.get(at + 1) {
            Some(b'"') | Some(b'\\') => {
                raw.push(bytes[at + 1]);
                at += 2;
            }
            Some(first) if first.is_ascii_digit() => {
                let octal = bytes[at + 1..].iter().take_while(|c| (b'0'..=b'7').contains(c)).count().min(3);
                let decoded = u8::from_str_radix(&inner[at + 1..at + 1 + octal], 8).unwrap_or(b'?');
                raw.push(decoded);
                at += 1 + octal;
            }
            _ => {
                raw.push(b'\\');
                at += 1;
            }
        }
    }
    // A name git escaped byte by byte is still the same name; bytes that do not read as UTF-8 stay as
    // they were written rather than being replaced.
    String::from_utf8(raw).unwrap_or_else(|_| inner.to_string())
}

/// The files written since the last commit, of those the scan read. Where a filesystem answers no
/// time, or there is no commit to measure against, this selects nothing — the alternative is to guess
/// that everything is new.
pub fn from_time(host: &Host, routes: &[Route]) -> Result<(Vec<String>, usize), String> {
    let project = host.project();
    let Some(head) =
        project.vcs_log(None, 1).map_err(|error| format!("上次提交的时间没读到：{error}"))?.first().map(|c| c.date)
    else {
        return Err("这个仓库还没有提交，文件时间没有可对照的基准".to_string());
    };
    let files: BTreeSet<String> = routes.iter().map(|r| r.file.clone()).collect();
    let (mut out, mut past) = (Vec::new(), 0);
    for (index, file) in files.iter().enumerate() {
        if index >= STAT_LIMIT {
            past = files.len() - STAT_LIMIT;
            break;
        }
        let said = project.stat(file).ok().and_then(|s| s.modified).map(|s| s as i64);
        if said.is_some_and(|when| when >= head) {
            out.push(file.clone());
        }
    }
    Ok((out, past))
}

/// Fills what the agent asked for. Each source runs only when it was wanted, and the words saying the
/// repository could not be read are carried once: both halves of it read the same git.
pub fn gather(
    host: &Host,
    routes: &[Route],
    want_git: bool,
    want_time: bool,
    given: &[String],
) -> (Touched, Vec<String>) {
    let mut touched = Touched::default();
    let (kept, unknown) = spell(host, given);
    touched.named = kept;
    if want_git {
        match from_git(host) {
            Ok(list) => touched.git = list,
            Err(why) => touched.blocked = Some(why),
        }
    }
    if want_time {
        match from_time(host, routes) {
            Ok((list, past)) => {
                touched.recent = list;
                touched.past = past;
            }
            // A project git cannot answer for has no commit to measure a file time against either, and
            // saying so twice in one answer helps nobody.
            Err(why) if touched.blocked.is_none() => touched.blocked = Some(why),
            Err(_) => {}
        }
    }
    (touched, unknown)
}

/// The endpoints a circle covers.
pub fn over(routes: &[Route], touched: &Touched) -> Vec<Route> {
    routes.iter().filter(|r| touched.why(&r.file).is_some()).cloned().collect()
}

/// The named files that hold no interface: a DTO or a service is a normal thing to have edited, so
/// this answers rather than stops — but it is said, because a whole batch of files with no routes is
/// how a wrong module root reads.
pub fn silent(routes: &[Route], named: &[String]) -> Vec<String> {
    named.iter().filter(|one| !routes.iter().any(|r| under(std::slice::from_ref(one), &r.file))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_stands_for_the_files_under_it() {
        let list = vec!["core/src/main/java/com/shop".to_string()];
        assert!(under(&list, "core/src/main/java/com/shop/OperatorController.java"));
        assert!(under(&list, "core/src/main/java/com/shop"));
        assert!(!under(&list, "core/src/main/java/com/shopkeeper/OperatorController.java"));
    }

    #[test]
    fn git_writes_a_chinese_folder_as_octal_escapes() {
        assert_eq!(quoted("\"src/\\344\\270\\255\\346\\226\\207/Order.java\""), "src/中文/Order.java");
        assert_eq!(quoted("src/Order.java"), "src/Order.java");
        assert_eq!(quoted("\"src/a\\\\b.java\""), "src/a\\b.java");
        assert_eq!(quoted("/dev/null"), "/dev/null");
    }

    #[test]
    fn a_monorepo_prefix_comes_off_and_a_plain_checkout_keeps_its_paths() {
        // The project is the checkout: git's paths are already the scan's, and the empty prefix says so.
        assert_eq!(prefixes("/home/dev/shop", &["/home/dev/shop".to_string()]), vec![String::new()]);
        assert_eq!(prefixes("/home/dev/shop/backend", &["/home/dev/shop".to_string()]), vec!["backend/".to_string()]);
        // A repository that does not hold this project answers nothing about it.
        assert_eq!(prefixes("/home/dev/shop", &["/home/dev/other".to_string()]), Vec::<String>::new());
        // Nested worktrees: the innermost one is tried first, so a submodule's paths stay its own.
        assert_eq!(
            prefixes("/home/dev/shop/plugin", &["/home/dev/shop".to_string(), "/home/dev/shop/plugin".to_string()]),
            vec!["plugin/".to_string(), String::new()]
        );
    }
}
