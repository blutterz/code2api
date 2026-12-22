//! What this repository answered last, remembered across its checkouts.
//!
//! The project's own file stays the only data an upload reads once it exists. This serves the first
//! upload of a fresh clone or worktree of a repository this machine has already answered for: the
//! answers are prefilled from a store keyed by the remote's identity, and the confirmation says so in
//! plain words. Editing and clearing go through the file; this only follows it.

use crate::mapping::Mapping;
use openidea_plugin::host;

/// The repository a remote URL names, spelled one way. ssh and https of the same address, with or
/// without credentials, a default port, or a `.git` tail, all agree on one identity — that is the
/// whole point. A local-path remote says nothing a folder key would not already say, so it has none.
pub fn identity(url: &str) -> Option<String> {
    let raw = url.trim().split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    let raw = raw.strip_suffix(".git").unwrap_or(raw);
    let (authority, path) = match raw.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split_once('/').unwrap_or((rest, "")),
        None => {
            // scp-ish `host:path`, which reads as a remote only when a real host precedes the colon
            let at = raw.find(':')?;
            let head = raw[..at].rsplit('@').next().unwrap_or("");
            if head.chars().count() < 2 || head.contains('/') {
                return None; // `D:\repos\x` and `/srv/a:b` are paths, not remotes
            }
            let path = raw[at + 1..].trim_matches('/');
            return (!path.is_empty()).then(|| format!("{}/{}", head.to_lowercase(), path));
        }
    };
    let host = authority.rsplit('@').next().unwrap_or("").to_lowercase();
    let host = match host.rsplit_once(':') {
        Some((head, port)) if matches!(port, "22" | "80" | "443") || port.is_empty() => head,
        _ => &host,
    };
    (!host.is_empty() && !path.is_empty()).then(|| format!("{host}/{}", path.trim_matches('/')))
}

/// The store key for the open project's repository: its remote's identity, or, for a linked worktree
/// with no remote to go by, the main checkout it hangs off. `None` means no memory applies.
fn key(scope: &str) -> Option<String> {
    let project = host::project_of(scope)?;
    let remotes = project.vcs_remotes().unwrap_or_default();
    let url = remotes
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| if remotes.len() == 1 { remotes.first() } else { None })
        .map(|(_, url)| url.clone())
        .filter(|url| !url.trim().is_empty());
    if let Some(url) = url {
        return Some(format!("remote-{}", identity(&url)?));
    }
    // A linked worktree keeps a `.git` file pointing into the main checkout's directory.
    let link = project.read_file(".git").ok()?.replace('\\', "/");
    let main = link.trim().strip_prefix("gitdir: ")?.rsplit_once("/.git/worktrees/")?.0;
    (!main.is_empty()).then(|| format!("remote-dir-{main}"))
}

/// The answers remembered for this repository, already read as a mapping. A store that cannot be
/// read, or holds text this version cannot parse, is worth exactly nothing: the upload asks.
pub fn remembered(scope: &str) -> Option<Mapping> {
    let text = host::storage::get(&key(scope)?).ok().flatten().filter(|text| Mapping::parse(text).is_ok())?;
    Mapping::parse(&text).ok()
}

/// Keeps the file's current answers under the repository's key, so the next checkout of it starts
/// from them. Written on every answer, since answers land in the file one at a time.
pub fn remember(scope: &str, map: &Mapping) {
    if let Some(key) = key(scope) {
        let _ = host::storage::set(&key, &map.text());
    }
}

/// Drops what was remembered, for 清除全部重来, answering whether there was anything to drop.
pub fn forget(scope: &str) -> bool {
    let Some(key) = key(scope) else {
        return false;
    };
    let had = host::storage::get(&key).ok().flatten().is_some();
    let _ = host::storage::delete(&key);
    had
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_transport_spellings_of_a_remote_are_one_repository() {
        let want = "github.com/blutterz/code2api";
        for url in [
            "https://github.com/blutterz/code2api.git",
            "ssh://git@github.com:22/blutterz/code2api.git",
            "git@github.com:blutterz/code2api.git",
            "HTTPS://GitHub.com/blutterz/code2api/",
            "https://github.com/blutterz/code2api#readme",
            "https://user:pass@github.com/blutterz/code2api.git",
        ] {
            assert_eq!(identity(url).as_deref(), Some(want), "{url}");
        }
    }

    #[test]
    fn hosts_and_nondefault_ports_stay_apart() {
        assert_ne!(identity("https://gitlab.example.com/a/b"), identity("https://github.com/a/b"));
        assert_eq!(identity("ssh://git@192.168.1.5:8022/team/repo.git").as_deref(), Some("192.168.1.5:8022/team/repo"));
        // a path keeps the case it was written with; only the host is folded
        assert_eq!(identity("https://github.com/Blutterz/Code2Api").as_deref(), Some("github.com/Blutterz/Code2Api"));
    }

    #[test]
    fn a_local_path_is_not_a_repository_identity() {
        assert_eq!(identity("/srv/git/code2api"), None);
        assert_eq!(identity("D:\\repos\\code2api"), None);
        assert_eq!(identity("file:///srv/git/code2api.git"), None);
        assert_eq!(identity(""), None);
    }
}
