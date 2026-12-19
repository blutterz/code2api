//! Rules-file tests. The `.apifox-helper.properties` failures reported against the previous
//! plugin are pinned here: a real file must load, and a broken line must cost one line only.

use code2api::config::ignore::{Attr, Key, Kind, RuleBook, Site, What, parse, split_terms};
use code2api::lang::jvm::{AnnArg, AnnValue, Annotation};

fn book(text: &str) -> RuleBook {
    let mut b = RuleBook::new();
    let issues = b.load(text, "", false);
    assert!(issues.is_empty(), "unexpected issues: {issues:?}");
    b
}

fn field_site<'a>(ty: &'a str, name: &'a str, anns: &'a [Annotation]) -> Site<'a> {
    Site::new("m/src/main/java/A.java", ty, name, anns)
}

fn ann(name: &str) -> Annotation {
    Annotation::new(name, 0)
}

fn ann_named(name: &str, attr: &str, value: &str) -> Annotation {
    let mut a = Annotation::new(name, 0);
    a.args.push(AnnArg { name: Some(attr.to_string()), value: AnnValue::Str(value.to_string()) });
    a
}

/// The file from a real RuoYi-style project: bare names, filters, placeholders, groovy.
#[test]
fn compat_file_loads_without_complaints() {
    let src = r#"
# 忽略字段
field.ignore=createdBy
field.ignore=updatedTime
field.ignore[com.ruoyi.domain.User.password]=true
# 类型映射
json.rule.convert[java.lang.Long]=java.lang.String
# 模块前缀
class.prefix.path=${server.servlet.context-path}
properties.additional=${module_path}/src/main/resources/application-dev.yml
folder.name=#folder
api.name=#api.name
method.return[#ajaxResult]=groovy: "com.demo.R<" + helper.resolveLink(it.doc("ajaxResult")) + ">"
"#;
    let mut b = book(src);
    assert!(b.is_ignored(What::Field, &field_site("com.ruoyi.domain.Audit", "createdBy", &[]), false));
    assert!(b.is_ignored(What::Field, &field_site("com.ruoyi.domain.User", "password", &[]), false));
    assert!(
        !b.is_ignored(What::Field, &field_site("com.ruoyi.domain.User", "nickname", &[]), false),
        "a filtered rule must not spread across its whole type"
    );
    let unfiltered = field_site("com.ruoyi.domain.Order", "", &[]);
    assert_eq!(b.ask(Attr::Convert, &unfiltered), None, "only java.lang.Long is remapped");
    let long = field_site("", "age", &[]);
    let long = Site { ty: "java.lang.Long", ..long };
    assert_eq!(b.ask(Attr::Convert, &long).as_deref(), Some("java.lang.String"));
    assert_eq!(
        b.prefix_path("m/src/main/java/A.java").as_deref(),
        Some("${server.servlet.context-path}"),
        "the placeholder reaches the caller that can expand it"
    );
    assert_eq!(
        b.additional("m/src/main/java/A.java"),
        vec!["${module_path}/src/main/resources/application-dev.yml".to_string()]
    );
    // Documented keys the plugin does not act on are kept, so they can be reported.
    assert_eq!(b.notes().len(), 3, "folder.name, api.name, method.return");
}

/// A marker key restates what the plugin already honours; an enum key is advice, not an error.
#[test]
fn doc_tag_keys_load_rather_than_warn() {
    let src = "ignore=#ignore\n\
               allow=#allow\n\
               enum.use.by.type=true\n\
               enum.use.custom[com.demo.SpeakerLightMode]=value\n\
               method.doc=#method\n";
    let b = book(src);
    assert_eq!(
        b.notes().iter().map(|r| r.key.clone()).collect::<Vec<_>>(),
        vec![
            Key::Noted("enum.use.by.type".to_string()),
            Key::Noted("enum.use.custom".to_string()),
            Key::Noted("method.doc".to_string()),
        ],
        "`ignore` and `allow` name the tags that work without a rule, so nothing is noted for them"
    );
}

/// The precedence the previous plugin had none of: code intent, exact rule, bare name.
#[test]
fn code_intent_versus_file_rules() {
    let json_ignore = [ann("JsonIgnore")];
    let mut b = book("field.ignore=secret\n");
    assert!(
        b.is_ignored(What::Field, &field_site("com.x.User", "secret", &json_ignore), true),
        "a name written alone does not overrule @JsonIgnore"
    );

    let mut b = book("field.ignore=secret\nallow.field=force:com.x.User.secret\n");
    let d = b.decision(What::Field, &field_site("com.x.User", "secret", &json_ignore), true);
    assert!(!d.ignored, "force: beats the code");
    assert!(d.forced);

    // An exact allow beats the file's own ignore line, even without force.
    let mut b = book("field.ignore=com.x.User.secret\nallow.field=com.x.User.secret\n");
    let d = b.decision(What::Field, &field_site("com.x.User", "secret", &json_ignore), true);
    assert!(!d.ignored, "allow and ignore of the same specificity: allow wins");
    let d = b.decision(What::Field, &field_site("com.x.User", "secret", &[]), false);
    assert!(!d.ignored);
}

/// `Type.*` covers every member of one type; `!` carves one member back out.
#[test]
fn wildcard_targets_and_carve_outs() {
    let mut b = book("ignore.field = com.x.Audit.*, createdBy, !com.x.User.createdBy\n");
    assert_eq!(b.rules()[0].terms[0].kind, Kind::Member { ty: Some("com.x.Audit".to_string()), name: "*".to_string() });
    assert!(b.is_ignored(What::Field, &field_site("com.x.Audit", "createdBy", &[]), false), "Type.*");
    assert!(b.is_ignored(What::Field, &field_site("com.x.Order", "createdBy", &[]), false), "bare name");
    assert!(
        !b.is_ignored(What::Field, &field_site("com.x.User", "createdBy", &[]), false),
        "the carve-out beats both, and the code too"
    );
    assert!(
        !b.is_ignored(What::Field, &field_site("com.x.User", "remark", &[]), false),
        "no term reaches an unrelated name"
    );

    let mut b = RuleBook::new();
    assert!(b.load("ignore.field = com.x.Audit.*\n", "", false).is_empty());
    assert!(b.is_ignored(What::Field, &field_site("com.x.Audit", "anything", &[]), false));
    assert!(!b.is_ignored(What::Field, &field_site("com.x.User", "anything", &[]), false));
    assert_eq!(b.rules().len(), 1);
}

/// Annotation targets read their attributes, which is how `@JsonIgnore(false)` gets excluded.
#[test]
fn annotation_targets_with_attributes() {
    let mut b = book("ignore.field = @com.demo.Internal\n");
    assert!(b.is_ignored(What::Field, &field_site("com.x.User", "note", &[ann("Internal")]), false));
    assert!(!b.is_ignored(What::Field, &field_site("com.x.User", "note", &[ann("Other")]), false));

    let mut b = book("ignore.param = @JsonIgnore#value=false\n");
    assert!(b.is_ignored(
        What::Param,
        &Site::new("m/A.java", "com.x.Query", "page", &[ann_named("JsonIgnore", "value", "false")]),
        false
    ));
    assert!(
        !b.is_ignored(What::Param, &Site::new("m/A.java", "com.x.Query", "page", &[ann("JsonIgnore")]), false),
        "a plain @JsonIgnore is not @JsonIgnore(value = false)"
    );
    assert!(!b.is_ignored(What::Param, &Site::new("m/A.java", "com.x.Query", "page", &[]), false));
}

/// `ignore.annotation` grows the blacklist; the annotation objects themselves stay data.
#[test]
fn annotation_blacklist_grows() {
    let mut b = RuleBook::new();
    assert!(b.load("ignore.annotation = @com.demo.Internal, @Deprecated\n", "", false).is_empty());
    let list = b.annotation_blacklist();
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].kind, Kind::Annotation { fq: "Deprecated".to_string(), attr: None, value: None });
    assert_eq!(b.rules()[0].key, Key::Annotation);
}

/// A rules file lives in a module: its rules must not leak to the next one.
#[test]
fn scopes_are_per_module_by_default() {
    let mut b = RuleBook::new();
    assert!(b.load("field.ignore=remark\n", "eairp-order/", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("eairp-order/src/main/java/A.java", "com.x.Order", "remark", &[]),
        false
    ));
    assert!(
        !b.is_ignored(What::Field, &Site::new("eairp-user/src/main/java/B.java", "com.x.User", "remark", &[]), false),
        "the file's own directory scopes its rules"
    );

    let mut b = RuleBook::new();
    assert!(b.load("[eairp-gateway/**]\nfield.ignore=traceId\n", "", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("eairp-gateway/src/main/java/A.java", "com.x.Req", "traceId", &[]),
        false
    ));
    assert!(!b.is_ignored(
        What::Field,
        &Site::new("eairp-order/src/main/java/A.java", "com.x.Req", "traceId", &[]),
        false
    ));
    // The scope line covers every rule below it, until the next one.
    assert!(b.load("field.ignore=spanId\n", "", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("eairp-gateway/src/main/java/B.java", "com.x.Req", "spanId", &[]),
        false
    ));
}

/// Reported bug: one bad line used to fail the file. Now it fails itself.
#[test]
fn broken_lines_only_cost_themselves() {
    let src = "this line has no equals\n\
               unknown.key=@Foo\n\
               ignore.field[com.x.User.password]\n\
               ignore.field=\n\
               [scope.unclosed\n\
               ignore.field=createdBy\n";
    let mut b = RuleBook::new();
    let issues = b.load(src, "", false);
    assert_eq!(issues.len(), 5, "{issues:?}");
    assert_eq!(b.rules().len(), 1, "the good line still loaded");
    assert!(b.is_ignored(What::Field, &field_site("com.x.Job", "createdBy", &[]), false));
    assert_eq!(issues[0].line, 0);
    assert_eq!(issues[4].line, 4, "issues keep the line they came from");
    let rules: Vec<&str> = issues.iter().map(|i| i.rule).collect();
    assert_eq!(rules, vec!["config.line", "config.key", "config.line", "config.value", "config.scope"]);
}

/// Renames, flags and aliases, in both spellings.
#[test]
fn mapping_rules() {
    let src = "field.name = com.x.User.id:userId\n\
               field.name[com.x.User.age]=userAge\n\
               field.required = com.x.User.name\n\
               field.readonly = com.x.User.token:false\n\
               class.alias = com.x.UserRes:用户响应\n";
    let mut b = book(src);
    assert_eq!(b.ask(Attr::FieldName, &field_site("com.x.User", "id", &[])).as_deref(), Some("userId"));
    assert_eq!(b.ask(Attr::FieldName, &field_site("com.x.User", "age", &[])).as_deref(), Some("userAge"));
    assert_eq!(b.flag(Attr::FieldRequired, &field_site("com.x.User", "name", &[])), Some(true));
    assert_eq!(b.flag(Attr::FieldReadonly, &field_site("com.x.User", "token", &[])), Some(false));
    assert_eq!(b.ask(Attr::FieldReadonly, &field_site("com.x.User", "id", &[])), None);
    let class = Site::new("m/src/main/java/A.java", "com.x.UserRes", "", &[]);
    assert_eq!(b.ask(Attr::ClassAlias, &class).as_deref(), Some("用户响应"));
}

/// A rule nobody hit is worth a hint; one that hit is not.
#[test]
fn dead_rules_are_reported() {
    let mut b = book("field.ignore=createdBy\nfield.ignore=obsoleteFlag\n");
    assert!(b.is_ignored(What::Field, &field_site("com.x.A", "createdBy", &[]), false));
    let dead = b.dead();
    assert_eq!(dead.len(), 1, "{dead:?}");
    assert_eq!(dead[0].describe(), "obsoleteFlag");
}

/// `option.*` feeds the settings layer.
#[test]
fn options_pass_through() {
    let mut b = book("option.unresolvedAs=skip-property\n");
    assert_eq!(b.option("unresolvedAs", "any/path").as_deref(), Some("skip-property"));
    assert_eq!(b.option("other", "any/path"), None);
}

/// The native dialect is strict: compat-only keys are an error, not a silent no-op.
#[test]
fn native_file_is_strict() {
    let mut b = RuleBook::new();
    let issues = b.load("folder.name=#folder\nignore.field=remark\n", "", true);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(b.rules().len(), 1);
}

/// Route rules match the assembled path; a path value is never read as an `old:new` pair.
#[test]
fn route_rules() {
    let mut b = book("ignore.path=/api/internal/**, /actuator/**\n");
    assert!(b.is_ignored(What::Path, &Site::route("m/src/main/java/C.java", "/api/internal/user/list"), false));
    assert!(!b.is_ignored(What::Path, &Site::route("m/src/main/java/C.java", "/api/user/list"), false));
}

#[test]
fn commas_inside_brackets_and_quotes_stay_in_one_term() {
    assert_eq!(split_terms("Map<String, String>,x"), vec!["Map<String, String>".to_string(), "x".to_string()]);
    assert_eq!(split_terms("\"a,b\",c"), vec!["\"a,b\"".to_string(), "c".to_string()]);
    assert_eq!(split_terms("{name: \"x\", value: \"y\"}"), vec!["{name: \"x\", value: \"y\"}".to_string()]);
}

/// Java properties continuation: one rule, and its issue still lands on the right line.
#[test]
fn continued_lines_join_and_keep_their_line() {
    let (rules, issues) = parse("ignore.field=one,\\\n  two\nbroken\n", "", false);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].terms.len(), 2, "`one, two` is one rule with two targets");
    assert!(issues.iter().any(|i| i.line == 2), "the bad line reports its own line");
}
