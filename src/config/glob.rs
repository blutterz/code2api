//! Path globs, written by hand: no regex crate (wasm size and fuel both matter here).
//!
//! Patterns are `/`-separated, like every path the host reports. `*` and `?` stay inside one
//! segment, `**` consumes whole segments, so `module/src/**/*.java` reads the way it looks.
//! Matching is exact on case: the host reports the same paths the glob author copies.

/// Whether a project-relative path matches a glob. Backslashes count as separators.
pub fn matches(pattern: &str, path: &str) -> bool {
    let pat = parts(pattern);
    let txt = parts(path);
    segs(&pat, &txt)
}

/// Whether a route path matches a pattern. A trailing `**` also matches the parent, so
/// `/api/internal/**` covers `/api/internal` itself.
pub fn matches_route(pattern: &str, route: &str) -> bool {
    matches(pattern, route)
}

/// A pattern with no separator is a module or directory name: it matches a path holding that
/// segment, which is how people scope a rule to one Maven module (`yeairp`, `yeairp-*`).
pub fn matches_any_segment(pattern: &str, path: &str) -> bool {
    if pattern.contains('/') || pattern.contains('\\') {
        return matches(pattern, path);
    }
    parts(path).iter().any(|s| wildcard(s, pattern))
}

fn parts(text: &str) -> Vec<&str> {
    text.split(['/', '\\']).filter(|s| !s.is_empty()).collect()
}

fn segs(pat: &[&str], txt: &[&str]) -> bool {
    let Some(head) = pat.first() else {
        return txt.is_empty();
    };
    if *head == "**" {
        // Try every split: `**` can swallow nothing, one segment, or the whole rest.
        return (0..=txt.len()).any(|i| segs(&pat[1..], &txt[i..]));
    }
    let Some(t) = txt.first() else {
        return pat.iter().all(|p| *p == "**");
    };
    wildcard(t, head) && segs(&pat[1..], &txt[1..])
}

/// One segment against one pattern: `*` any run, `?` one character.
pub fn wildcard(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    walk(&t, &p)
}

fn walk(t: &[char], p: &[char]) -> bool {
    let Some(head) = p.first() else {
        return t.is_empty();
    };
    match *head {
        '*' => (0..=t.len()).any(|i| walk(&t[i..], &p[1..])),
        '?' => !t.is_empty() && walk(&t[1..], &p[1..]),
        c => !t.is_empty() && t[0] == c && walk(&t[1..], &p[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_and_double_star() {
        assert!(matches("module-a/**", "module-a/src/main/java/X.java"));
        assert!(matches("**/dto/*.java", "a/b/dto/User.java"));
        assert!(!matches("**/dto/*.java", "a/b/dto/nested/User.java"));
        assert!(matches("a/*/c", "a/b/c"));
        assert!(!matches("a/*/c", "a/b/x/c"));
        assert!(matches("module-a", "module-a"));
    }

    #[test]
    fn names_without_separators_reach_any_segment() {
        assert!(matches_any_segment("yeairp", "yeairp/src/main/java/A.java"));
        assert!(matches_any_segment("yeairp", "parent/yeairp/src/A.java"));
        assert!(matches_any_segment("yeairp-*", "parent/yeairp-core/src/A.java"));
        assert!(!matches_any_segment("yeairp", "parent/yeairp-core/src/A.java"), "a name is not a prefix");
        assert!(!matches_any_segment("yeairp", "parent/core/src/A.java"));
        assert!(matches_any_segment("**/dto/**", "m/src/dto/User.java"));
    }

    #[test]
    fn single_character_wildcards() {
        assert!(wildcard("User", "User"));
        assert!(wildcard("Users", "User?"));
        assert!(wildcard("a.b", "a?b"), "? stands for any one character");
        assert!(!wildcard("Users1", "User?"));
        assert!(!wildcard("ab", "a?b"));
        assert!(wildcard("getXxx", "get*"));
    }

    #[test]
    fn routes_match_prefix_and_tail() {
        assert!(matches_route("/api/internal/**", "/api/internal/user/list"));
        assert!(matches_route("/api/internal/**", "/api/internal"));
        assert!(matches_route("/api/*/list", "/api/user/list"));
        assert!(!matches_route("/api/*/list", "/api/user/get"));
    }
}
