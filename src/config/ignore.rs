//! The ignore-rule engine: one loader for `.code2api.properties` and `.apifox-helper.properties`.
//!
//! The two file names differ only in how strict the key set is, so they share this parser.
//! Everything a line gets wrong becomes an [`Issue`] and the rest of the file still loads —
//! a typo in one rule must not cost a team the other ninety, which is what the previous
//! plugin did when one unreadable value made it reject the whole file.
//!
//! Several shapes of line are accepted, because all of them are in the wild:
//!
//! ```properties
//! field.ignore=createdBy,updatedTime          # bare names, one rule per key
//! field.ignore[com.x.User.password]=true      # a filter carries the target
//! ignore.field = com.x.User.password          # native, comma list of targets
//! allow.field  = force:com.x.User.secret      # beats @JsonIgnore written in the code
//! field.name   = com.x.User.id:userId         # native `target:new value`
//! class.prefix.path=${server.servlet.context-path}
//! #max.deep=20                                # a setting in the Apifox Helper spelling
//! [eairp-gateway/**]                          # scopes the lines below it
//! ```

use crate::lang::issue::Issue;
use crate::lang::jvm::Annotation;

use super::glob;

/// What kind of declaration a rule answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Class,
    Field,
    Param,
    Method,
    Path,
}

/// A rule that rewrites or flags something instead of dropping it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attr {
    FieldName,
    FieldType,
    FieldReadonly,
    FieldRequired,
    ClassAlias,
    ClassType,
    /// `json.rule.convert[java.lang.Long]=java.lang.String`
    Convert,
    /// `class.prefix.path`
    PrefixPath,
    /// `properties.additional`
    Additional,
}

impl Attr {
    /// Which declarations the rule may touch, `None` for the module-wide keys.
    pub fn what(self) -> Option<What> {
        match self {
            Attr::FieldName | Attr::FieldType | Attr::FieldReadonly | Attr::FieldRequired => Some(What::Field),
            Attr::ClassAlias | Attr::ClassType | Attr::Convert => Some(What::Class),
            Attr::PrefixPath | Attr::Additional => None,
        }
    }

    /// For a flag rule a target written without a value means yes.
    fn default_to(self) -> Option<&'static str> {
        match self {
            Attr::FieldReadonly | Attr::FieldRequired => Some("true"),
            _ => None,
        }
    }
}

/// The left-hand side of a line, normalised across the native and the compatible spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// `ignore.field`, `field.ignore`, …
    Ignore(What),
    /// `allow.field`, …
    Allow(What),
    /// `ignore.annotation`: grows the annotation blacklist the schema layer applies.
    Annotation,
    Attr(Attr),
    /// `option.<name>`
    Option(String),
    /// a key Apifox Helper documents and this plugin does not act on yet
    Noted(String),
}

/// The part of a rule that matches a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `com.x.BaseResult`
    Type(String),
    /// `com.x.User.password`, or a bare `password` that matches in any type
    Member { ty: Option<String>, name: String },
    /// `@com.x.JsonIgnore`, `@JsonIgnore#value`, `@Foo#flag=true`
    Annotation { fq: String, attr: Option<String>, value: Option<String> },
    /// `/api/internal/**`
    Path(String),
    /// kept verbatim: `${server.servlet.context-path}`, `groovy: …`, `{name: "x"}`
    Raw(String),
}

/// One comma-separated entry of a rule's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub kind: Kind,
    /// `!payload`: a carve-out — this site is *not* affected by the rule.
    pub bang: bool,
    /// `force:payload`: beats the intent written in the code itself.
    pub force: bool,
    /// The value a mapping rule assigns when the term matches.
    pub to: Option<String>,
}

/// One loaded line, with the scope it was written under.
#[derive(Clone, Debug)]
pub struct Rule {
    pub key: Key,
    pub terms: Vec<Term>,
    /// `[glob,…]` scopes; empty means the declaring file's own directory.
    pub scopes: Vec<String>,
    /// Directory of the file that declared the rule, with a trailing `/`, `""` for the root.
    pub base: String,
    /// Raw value text: the module prefix, the extra file list, an unapplied value.
    pub raw: String,
    pub line: u32,
}

impl Rule {
    /// Which question the rule answers, if it answers one.
    pub fn what(&self) -> Option<What> {
        match &self.key {
            Key::Ignore(w) | Key::Allow(w) => Some(*w),
            Key::Attr(a) => a.what(),
            Key::Annotation | Key::Option(_) | Key::Noted(_) => None,
        }
    }

    /// The rule as its author wrote it, for messages.
    pub fn describe(&self) -> String {
        if self.terms.is_empty() {
            self.raw.clone()
        } else {
            self.terms.iter().map(term_text).collect::<Vec<_>>().join(", ")
        }
    }
}

fn term_text(t: &Term) -> String {
    let mut s = String::new();
    if t.bang {
        s.push('!');
    }
    if t.force {
        s.push_str("force:");
    }
    match &t.kind {
        Kind::Type(n) => s.push_str(n),
        Kind::Member { ty, name } => {
            if let Some(ty) = ty {
                s.push_str(ty);
                s.push('.');
            }
            s.push_str(name);
        }
        Kind::Annotation { fq, attr, value } => {
            s.push('@');
            s.push_str(fq);
            if let Some(a) = attr {
                s.push('#');
                s.push_str(a);
            }
            if let Some(v) = value {
                s.push('=');
                s.push_str(v);
            }
        }
        Kind::Path(p) => s.push_str(p),
        Kind::Raw(r) => s.push_str(r),
    }
    if let Some(to) = &t.to {
        s.push(':');
        s.push_str(to);
    }
    s
}

/// One rule's claim on a site.
#[derive(Clone, Copy, Debug)]
struct Vote {
    score: u16,
    ignore: bool,
    rule: Option<usize>,
    force: bool,
}

/// Outcome of [`RuleBook::decision`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Decision {
    pub ignored: bool,
    /// a `force:` rule beat what the code said
    pub forced: bool,
    pub rule: Option<usize>,
}

/// One declaration, as far as a rule can see it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Site<'a> {
    /// Project-relative path of the file declaring it.
    pub path: &'a str,
    /// Fully-qualified type that declares the member; `""` when unresolved.
    pub ty: &'a str,
    /// Member name, or the type's own name for a class-level question.
    pub name: &'a str,
    /// Annotations written on it.
    pub anns: &'a [Annotation],
    /// Route path, for `ignore.path` rules.
    pub route: Option<&'a str>,
}

impl<'a> Site<'a> {
    pub fn new(path: &'a str, ty: &'a str, name: &'a str, anns: &'a [Annotation]) -> Self {
        Self { path, ty, name, anns, route: None }
    }

    /// A route-only site, for `ignore.path`.
    pub fn route(path: &'a str, route: &'a str) -> Self {
        Self { path, route: Some(route), ..Default::default() }
    }
}

/// Everything the project's properties files say about what to leave out and what to rename.
#[derive(Clone, Debug, Default)]
pub struct RuleBook {
    rules: Vec<Rule>,
    hits: Vec<u32>,
}

impl RuleBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Loads one properties file. `base` is its directory with a trailing `/`, `""` for the root.
    pub fn load(&mut self, text: &str, base: &str, native: bool) -> Vec<Issue> {
        let (rules, issues) = parse(text, base, native);
        self.hits.resize(self.hits.len() + rules.len(), 0);
        self.rules.extend(rules);
        issues
    }

    /// Rules that matched nothing during a scan: usually a renamed field or a stale module.
    pub fn dead(&self) -> Vec<&Rule> {
        self.rules
            .iter()
            .zip(self.hits.iter())
            .filter(|(r, hits)| **hits == 0 && r.what().is_some())
            .map(|(r, _)| r)
            .collect()
    }

    /// Rules the plugin knows but does not apply: advice for the person who wrote them.
    pub fn notes(&self) -> Vec<&Rule> {
        self.rules.iter().filter(|r| matches!(r.key, Key::Noted(_))).collect()
    }

    fn mark(&mut self, i: usize) {
        if let Some(h) = self.hits.get_mut(i) {
            *h += 1;
        }
    }

    /// Whether a site is dropped, given what the code itself says (`code` = the caller found
    /// `@JsonIgnore`, `@ignore`, `@Schema(hidden)` or a `transient` modifier on it).
    pub fn is_ignored(&mut self, what: What, site: &Site<'_>, code: bool) -> bool {
        self.decision(what, site, code).ignored
    }

    /// The same answer with the winning rule, so the caller can explain itself in the UI.
    pub fn decision(&mut self, what: What, site: &Site<'_>, code: bool) -> Decision {
        let mut votes: Vec<Vote> = Vec::new();
        let mut matched: Vec<usize> = Vec::new();
        for (i, rule) in self.rules.iter().enumerate() {
            let drops = matches!(rule.key, Key::Ignore(_));
            let keeps = matches!(rule.key, Key::Allow(_));
            if !(drops || keeps) || rule.what() != Some(what) || !in_scope(rule, site.path) {
                continue;
            }
            for term in &rule.terms {
                let Some(base) = term_score(term, site) else { continue };
                matched.push(i);
                votes.push(Vote {
                    score: base + u16::from(keeps),
                    ignore: drops && !term.bang,
                    rule: Some(i),
                    force: term.force,
                });
            }
        }
        if code {
            votes.push(Vote { score: CODE, ignore: true, rule: None, force: false });
        }
        // Every rule that reached this site counts as used, winner or not.
        for i in matched {
            self.mark(i);
        }
        // An allow beats an ignore of the same specificity; `!` and `force:` lift a term above
        // everything a plain target can reach.
        match votes.into_iter().max_by_key(|v| (v.score, u16::from(!v.ignore))) {
            Some(v) => Decision { ignored: v.ignore, forced: v.force && !v.ignore, rule: v.rule },
            None => Decision::default(),
        }
    }

    /// The value a rewrite rule sets for this site, strongest match first.
    pub fn ask(&mut self, attr: Attr, site: &Site<'_>) -> Option<String> {
        let mut found: Vec<(u16, usize, String)> = Vec::new();
        for (i, rule) in self.rules.iter().enumerate() {
            if rule.key != Key::Attr(attr) || !in_scope(rule, site.path) {
                continue;
            }
            for term in &rule.terms {
                let Some(to) = term.to.clone() else { continue };
                if let Some(score) = term_score(term, site) {
                    found.push((score, i, to));
                }
            }
        }
        found.sort_by_key(|(score, _, _)| *score);
        let winner = found.last().cloned();
        if let Some((_, i, _)) = &winner {
            self.mark(*i);
        }
        winner.map(|(_, _, to)| to)
    }

    /// A boolean rule (`field.readonly[…]=false`).
    pub fn flag(&mut self, attr: Attr, site: &Site<'_>) -> Option<bool> {
        match self.ask(attr, site)?.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// `class.prefix.path` for a file. The value is returned as written, `${…}` included, so
    /// the caller can expand it against the module's `application.yml`.
    pub fn prefix_path(&mut self, path: &str) -> Option<String> {
        let index = self.module_rule(Attr::PrefixPath, path)?;
        self.mark(index);
        let raw = self.rules[index].raw.clone();
        (!raw.is_empty()).then_some(raw)
    }

    /// `properties.additional`: extra files to load, as written.
    pub fn additional(&mut self, path: &str) -> Vec<String> {
        let Some(index) = self.module_rule(Attr::Additional, path) else {
            return Vec::new();
        };
        self.mark(index);
        split_terms(&self.rules[index].raw)
    }

    /// `option.<name>`: a setting the file overrides. The last one written wins, as everywhere
    /// else — which is what lets a project file overrule the text typed into the settings page.
    pub fn option(&mut self, name: &str, path: &str) -> Option<String> {
        let index = self
            .rules
            .iter()
            .rposition(|r| matches!(&r.key, Key::Option(k) if k == name) && in_scope(r, path) && !r.raw.is_empty())?;
        self.mark(index);
        Some(self.rules[index].raw.clone())
    }

    /// `ignore.annotation` targets: merged into the built-in annotation blacklist.
    pub fn annotation_blacklist(&self) -> Vec<&Term> {
        self.rules.iter().filter(|r| matches!(r.key, Key::Annotation)).flat_map(|r| &r.terms).collect()
    }

    fn module_rule(&self, attr: Attr, path: &str) -> Option<usize> {
        self.rules.iter().rposition(|r| r.key == Key::Attr(attr) && !r.raw.is_empty() && in_scope(r, path))
    }
}

/// `@JsonIgnore` written in the source: stronger than a name written alone, weaker than an
/// exact `Type.member` rule — so a file can still overrule it, but only with `force:`.
const CODE: u16 = 3;

fn in_scope(rule: &Rule, path: &str) -> bool {
    if rule.scopes.is_empty() {
        return rule.base.is_empty() || path.starts_with(&rule.base);
    }
    rule.scopes.iter().any(|s| glob::matches_any_segment(s, path))
}

/// Specificity of a term against a site, `None` when it does not apply.
///
/// An exact `Type.member` outranks a name written alone, which outranks an annotation: the
/// more of the site a rule spells out, the more surely the author meant it.
fn term_score(term: &Term, site: &Site<'_>) -> Option<u16> {
    let base = match &term.kind {
        Kind::Type(fq) if type_matches(fq, site) => 3,
        Kind::Member { ty, name }
            if !site.name.is_empty()
                && name_matches(name, site.name)
                && ty.as_ref().is_none_or(|t| type_matches(t, site)) =>
        {
            if ty.is_some() {
                3
            } else {
                1
            }
        }
        Kind::Annotation { fq, attr, value } if ann_matches(site.anns, fq, attr.as_deref(), value.as_deref()) => 2,
        Kind::Path(p) if site.route.is_some_and(|r| glob::matches_route(p, r)) => 3,
        _ => return None,
    };
    Some(base + if term.force { 4 } else { 0 } + if term.bang { 8 } else { 0 })
}

/// A dotted term names one type exactly; a simple one may match any package.
fn type_matches(fq: &str, site: &Site<'_>) -> bool {
    if site.ty.is_empty() {
        return false;
    }
    if fq.contains('.') { site.ty == fq } else { simple(site.ty) == fq }
}

fn simple(ty: &str) -> &str {
    ty.rsplit('.').next().unwrap_or(ty)
}

fn ann_matches(anns: &[Annotation], fq: &str, attr: Option<&str>, value: Option<&str>) -> bool {
    anns.iter().any(|a| {
        if a.name != fq && a.simple() != simple(fq) {
            return false;
        }
        let Some(attr) = attr else { return true };
        let Some(arg) = a.arg(attr) else { return false };
        match value {
            None => true,
            Some(want) => arg.as_string().is_some_and(|s| s == want) || arg.raw() == want,
        }
    })
}

/// Reads a properties file into `(rules, issues)`. Never fails.
pub fn parse(text: &str, base: &str, native: bool) -> (Vec<Rule>, Vec<Issue>) {
    let mut rules = Vec::new();
    let mut issues = Vec::new();
    let mut scopes: Vec<String> = Vec::new();
    for (line, raw) in join_continuations(text) {
        let text = raw.trim();
        if let Some((name, value)) = setting(text, native) {
            rules.push(Rule {
                key: setting_key(name),
                terms: Vec::new(),
                scopes: scopes.clone(),
                raw: value.to_string(),
                line,
                base: base.to_string(),
            });
            continue;
        }
        if text.is_empty() || text.starts_with('#') || text.starts_with('!') {
            continue;
        }
        if text.starts_with('[') {
            if let Some(s) = scope_list(text, line, &mut issues) {
                scopes = s;
            }
            continue;
        }
        let Some((key, value)) = text.split_once('=') else {
            issues.push(Issue::new(line, 0, "config.line", "缺少 `=`，该行被忽略".to_string()));
            continue;
        };
        let (key, filter) = split_filter(key.trim());
        let value = value.trim();
        let Some(key) = key_of(key, native) else {
            issues.push(Issue::new(line, 0, "config.key", format!("未知的规则 key `{key}`，该行被忽略")));
            continue;
        };
        let terms = terms(&key, filter, value, line, &mut issues);
        // A rule with nothing to match can never fire; the keys that carry a plain value keep it.
        if terms.is_empty()
            && !matches!(key, Key::Noted(_) | Key::Option(_) | Key::Attr(Attr::PrefixPath | Attr::Additional))
        {
            continue;
        }
        rules.push(Rule { terms, scopes: scopes.clone(), raw: value.to_string(), line, base: base.to_string(), key });
    }
    (rules, issues)
}

/// `[glob,glob]` on its own line scopes the lines below it, until the next such line.
fn scope_list(line: &str, n: u32, issues: &mut Vec<Issue>) -> Option<Vec<String>> {
    if !line.ends_with(']') {
        issues.push(Issue::new(n, 0, "config.scope", "作用域 `[…]` 没有闭合".to_string()));
        return None;
    }
    let inner = line.trim_start_matches('[').trim_end_matches(']');
    Some(split_terms(inner).into_iter().map(|s| s.trim().to_string()).collect())
}

/// `key[filter]` — in the compatible spelling the filter carries the target.
fn split_filter(key: &str) -> (&str, Option<&str>) {
    match key.split_once('[') {
        Some((k, rest)) => (k, rest.strip_suffix(']')),
        None => (key, None),
    }
}

/// Maps every spelling of a rule onto one [`Key`]; `None` means the key is unknown.
fn key_of(key: &str, native: bool) -> Option<Key> {
    let known = match key {
        "ignore.class" | "class.ignore" => Key::Ignore(What::Class),
        "ignore.field" | "field.ignore" => Key::Ignore(What::Field),
        "ignore.param" | "param.ignore" => Key::Ignore(What::Param),
        "ignore.method" | "method.ignore" => Key::Ignore(What::Method),
        "ignore.path" | "path.ignore" => Key::Ignore(What::Path),
        "allow.class" | "class.allow" => Key::Allow(What::Class),
        "allow.field" | "field.allow" => Key::Allow(What::Field),
        "allow.param" | "param.allow" => Key::Allow(What::Param),
        "allow.method" | "method.allow" => Key::Allow(What::Method),
        "allow.path" | "path.allow" => Key::Allow(What::Path),
        "ignore.annotation" => Key::Annotation,
        // These two only restate the doc tag names the plugin honours on its own, so the line
        // is accepted and nothing more follows from it.
        "ignore" | "allow" => return Some(Key::Option(key.to_string())),
        "field.name" => Key::Attr(Attr::FieldName),
        "field.type" => Key::Attr(Attr::FieldType),
        "field.readonly" => Key::Attr(Attr::FieldReadonly),
        "field.required" => Key::Attr(Attr::FieldRequired),
        "class.name" | "class.alias" => Key::Attr(Attr::ClassAlias),
        "class.type" => Key::Attr(Attr::ClassType),
        "json.rule.convert" => Key::Attr(Attr::Convert),
        "class.prefix.path" => Key::Attr(Attr::PrefixPath),
        "properties.additional" => Key::Attr(Attr::Additional),
        _ if key.strip_prefix("option.").is_some_and(|rest| !rest.is_empty()) => {
            return Some(Key::Option(key["option.".len()..].to_string()));
        }
        _ if !native && NOTED.contains(&key) => return Some(Key::Noted(key.to_string())),
        _ => return None,
    };
    Some(known)
}

/// Apifox Helper keys that need the doc-comment and annotation layers, so they are kept and
/// reported rather than silently dropped.
const NOTED: &[&str] = &[
    "folder.name",
    "api.name",
    "api.tags",
    "class.doc",
    "field.doc",
    "field.mock",
    "method.doc",
    "method.description",
    "method.return",
    "enum.use.by.type",
    "enum.use.custom",
    "method.additional.header",
    "method.defaultContentType",
    "method.request.replace",
    "method.response.replace",
];

/// Apifox Helper writes its own settings as `#max.deep=10`, and a project that came from it keeps
/// the lines. In a compatible file such a line is a setting; `# 说明=x` and every other `#` line
/// stay comments, and in the native file a comment is always just a comment.
fn setting(text: &str, native: bool) -> Option<(&str, &str)> {
    if native {
        return None;
    }
    let rest = text.strip_prefix('#')?;
    if !rest.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
        return None;
    }
    let (name, value) = rest.split_once('=')?;
    let name = name.trim_end();
    let spelled = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    spelled.then_some((name, value.trim()))
}

/// Of the settings written that way, only the ones with a consumer are read: the rest are kept and
/// reported, so a team sees that `#max.elements=512` carried over without doing anything yet.
fn setting_key(name: &str) -> Key {
    match name {
        "max.deep" => Key::Option(name.to_string()),
        _ => Key::Noted(name.to_string()),
    }
}

/// The value side of a line: a filter-wrapped target, or a comma list of them.
fn terms(key: &Key, filter: Option<&str>, value: &str, line: u32, issues: &mut Vec<Issue>) -> Vec<Term> {
    let attr = match key {
        Key::Attr(a) => Some(*a),
        _ => None,
    };
    if let Some(filter) = filter.filter(|f| !f.is_empty()) {
        let mut term = payload(filter, line, issues);
        term.to = match attr {
            Some(_) if !value.is_empty() => Some(value.to_string()),
            Some(a) => a.default_to().map(str::to_string),
            None => None,
        };
        return vec![term];
    }
    if value.is_empty() {
        issues.push(Issue::new(line, 0, "config.value", "规则没有匹配目标".to_string()));
        return Vec::new();
    }
    if let Some(a) = attr {
        return split_terms(value).into_iter().map(|p| mapped(a, p.trim(), line, issues)).collect();
    }
    split_terms(value).into_iter().map(|p| payload(p.trim(), line, issues)).collect()
}

/// `target:new value`, or a bare target that means `true` for a flag rule.
fn mapped(attr: Attr, part: &str, line: u32, issues: &mut Vec<Issue>) -> Term {
    if let Some((from, to)) = split_pair(part, attr) {
        let mut term = payload(from, line, issues);
        term.to = Some(to.to_string());
        return term;
    }
    let mut term = payload(part, line, issues);
    term.to = attr.default_to().map(str::to_string);
    if term.to.is_none() && !matches!(attr, Attr::PrefixPath | Attr::Additional) {
        issues.push(Issue::new(line, 0, "config.value", format!("`{part}` 应写成 `目标:新值`，该行不会生效")));
    }
    term
}

/// Splits `old:new`, leaving `${…}` values and whole-path values alone.
fn split_pair(part: &str, attr: Attr) -> Option<(&str, &str)> {
    if matches!(attr, Attr::PrefixPath | Attr::Additional) {
        return None;
    }
    let (head, tail) = part.split_once(':')?;
    let (head, tail) = (head.trim(), tail.trim());
    (!head.is_empty() && !tail.is_empty() && ident_path(head)).then_some((head, tail))
}

/// One `!`/`force:`-prefixed payload.
fn payload(text: &str, line: u32, issues: &mut Vec<Issue>) -> Term {
    let mut bang = false;
    let mut force = false;
    let mut rest = text.trim();
    loop {
        if let Some(r) = rest.strip_prefix('!') {
            bang = true;
            rest = r.trim();
        } else if let Some(r) = rest.strip_prefix("force:") {
            force = true;
            rest = r.trim();
        } else {
            break;
        }
    }
    if rest.is_empty() {
        issues.push(Issue::new(line, 0, "config.value", "空的规则目标".to_string()));
    }
    Term { kind: classify(rest), bang, force, to: None }
}

/// Sorts a target into type, member, annotation, route or data.
fn classify(text: &str) -> Kind {
    if let Some(rest) = text.strip_prefix('@') {
        let (fq, attr) = rest.split_once('#').unwrap_or((rest, ""));
        let (attr, value) = match attr.split_once('=') {
            Some((a, v)) => (Some(a.trim().to_string()), Some(v.trim().to_string())),
            None if !attr.is_empty() => (Some(attr.trim().to_string()), None),
            _ => (None, None),
        };
        return Kind::Annotation { fq: fq.trim().to_string(), attr, value };
    }
    if text.starts_with("${") || !ident_path(text) {
        return Kind::Raw(text.to_string());
    }
    if text.starts_with('/') {
        return Kind::Path(text.to_string());
    }
    let last = text.rsplit('.').next().unwrap_or(text);
    if text.contains('.') && !last.starts_with(char::is_uppercase) {
        return Kind::Member { ty: Some(text[..text.len() - last.len() - 1].to_string()), name: last.to_string() };
    }
    if last.starts_with(char::is_uppercase) {
        return Kind::Type(text.to_string());
    }
    Kind::Member { ty: None, name: text.to_string() }
}

/// A dotted run of identifier characters, optionally with wildcards. `${…}`, `groovy: …` and
/// object literals are data, not names.
fn ident_path(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '$' | '/' | '*' | '?'))
}

/// A target name, where `*` stands for every member of its type.
fn name_matches(term: &str, name: &str) -> bool {
    term == name || (term == "*" && !name.is_empty())
}

/// Splits a value at depth-0 commas, honouring brackets, braces and quotes.
pub fn split_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    for c in text.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        if matches!(c, '"' | '\'') {
            quote = Some(c);
            cur.push(c);
            continue;
        }
        if matches!(c, '(' | '[' | '{' | '<') {
            depth += 1;
        } else if matches!(c, ')' | ']' | '}' | '>') {
            depth -= 1;
        }
        if c == ',' && depth == 0 {
            out.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push(c);
    }
    out.push(cur);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// Java properties continuation: a trailing `\` joins the next line. Yields the physical line
/// each logical line began on, so issues land on the right one.
fn join_continuations(text: &str) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    let mut pending = String::new();
    let mut start = 0u32;
    let mut open = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim_end();
        if !open {
            start = n as u32;
            pending.clear();
        }
        if let Some(head) = line.strip_suffix('\\') {
            pending.push_str(head.trim_end());
            pending.push(' ');
            open = true;
            continue;
        }
        pending.push_str(line);
        open = false;
        out.push((start, std::mem::take(&mut pending)));
    }
    if open {
        out.push((start, std::mem::take(&mut pending)));
    }
    out
}
