//! Rules-file tests. The `.apifox-helper.properties` failures reported against the previous
//! plugin are pinned here: a real file must load, and a broken line must cost one line only.
//! The rules box on the settings page goes through the same engine, so its place in the order is
//! pinned here too.

use code2api::config::ignore::{Attr, Key, Kind, RuleBook, Site, What, parse, split_terms};
use code2api::config::{DEEPEST, Prefs};
use code2api::lang::jvm::{AnnArg, AnnValue, Annotation};
use code2api::resolve::{Config, MemorySources};

/// The ceiling the settings box publishes: past it the scan stops reading, and says so once.
const LIMIT: usize = 500;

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
    assert!(b.load("field.ignore=remark\n", "mall-order/", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("mall-order/src/main/java/A.java", "com.x.Order", "remark", &[]),
        false
    ));
    assert!(
        !b.is_ignored(What::Field, &Site::new("mall-user/src/main/java/B.java", "com.x.User", "remark", &[]), false),
        "the file's own directory scopes its rules"
    );

    let mut b = RuleBook::new();
    assert!(b.load("[mall-gateway/**]\nfield.ignore=traceId\n", "", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("mall-gateway/src/main/java/A.java", "com.x.Req", "traceId", &[]),
        false
    ));
    assert!(!b.is_ignored(
        What::Field,
        &Site::new("mall-order/src/main/java/A.java", "com.x.Req", "traceId", &[]),
        false
    ));
    // The scope line covers every rule below it, until the next one.
    assert!(b.load("field.ignore=spanId\n", "", false).is_empty());
    assert!(b.is_ignored(
        What::Field,
        &Site::new("mall-gateway/src/main/java/B.java", "com.x.Req", "spanId", &[]),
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

/// Apifox Helper spells its settings with a leading `#`, and a migrated project keeps the lines.
#[test]
fn a_hash_line_is_a_setting_only_when_it_names_one() {
    let src = "#max.deep=20\n#dev=false\n#auto.format.url=true\n#max.elements=512\n# 说明=给同事看的\n#-\n";
    let (rules, issues) = parse(src, "", false);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(rules.len(), 4, "a `#` line with a name and an `=` is the setting, the rest are notes");
    assert_eq!(rules[0].key, Key::Option("max.deep".to_string()));
    assert_eq!(rules[0].raw, "20");
    assert_eq!(
        rules[1..].iter().map(|r| r.key.clone()).collect::<Vec<_>>(),
        vec![
            Key::Noted("dev".to_string()),
            Key::Noted("auto.format.url".to_string()),
            Key::Noted("max.elements".to_string())
        ],
        "a setting with no consumer here is still kept, so the panel can say so"
    );

    let b = book("# 说明=给同事看的\n#\n#max.deep\n# 说明=x\nignore.field=remark\n");
    assert_eq!(b.rules().len(), 1, "a note, a bare `#`, a name without `=`: all still comments");
}

/// The strict dialect takes no setting written that way; its `#` is a comment and nothing else.
#[test]
fn a_native_file_keeps_its_comments() {
    let (rules, issues) = parse("#max.deep=20\n", "", true);
    assert!(rules.is_empty(), "{rules:?}");
    assert!(issues.is_empty(), "{issues:?}");
}

/// `option.*` answers the line written last, which is what lets a file overrule the settings page.
#[test]
fn the_option_written_later_is_the_option_read() {
    let mut b = book("option.unresolvedAs=skip-property\n");
    assert_eq!(b.option("unresolvedAs", "any/path").as_deref(), Some("skip-property"));
    assert_eq!(b.option("other", "any/path"), None);
    assert!(b.load("option.unresolvedAs=ignore-property\n", "order/", false).is_empty());
    assert_eq!(b.option("unresolvedAs", "order/src/main/java/A.java").as_deref(), Some("ignore-property"));
}

/// The rules box on the settings page is one more compatible file, read at the root scope.
#[test]
fn the_page_speaks_under_the_project_files() {
    let mut src = MemorySources::new();
    src.add("order/.apifox-helper.properties", "field.name=com.x.User.id:fromFile\nfield.ignore=remark\n");
    let prefs = Prefs {
        rules: Some("field.name=com.x.User.id:fromPage\nfield.ignore=traceId\nunknown.key=@Foo\n".into()),
        ..Default::default()
    };
    let mut cfg = Config::load_with(&src, &prefs);
    assert_eq!(cfg.issues.len(), 1, "{:?}", cfg.issues);
    assert!(cfg.issues[0].message.starts_with("设置页自定义规则："), "{:?}", cfg.issues[0]);

    let in_order = Site::new("order/src/main/java/A.java", "com.x.User", "id", &[]);
    let in_user = Site::new("user/src/main/java/B.java", "com.x.User", "id", &[]);
    assert_eq!(cfg.book.ask(Attr::FieldName, &in_order).as_deref(), Some("fromFile"), "the file gets the last word");
    assert_eq!(
        cfg.book.ask(Attr::FieldName, &in_user).as_deref(),
        Some("fromPage"),
        "the page reaches the other module"
    );
    assert!(
        cfg.book.is_ignored(What::Field, &Site::new("user/src/main/java/B.java", "com.x.Req", "traceId", &[]), false),
        "an ignore written on the page works like one written in a file"
    );
    assert!(
        cfg.book.is_ignored(What::Field, &Site::new("order/src/main/java/A.java", "com.x.Order", "remark", &[]), false),
        "and so does the project's own"
    );
}

/// `#max.deep` is the one setting a rules file writes that the scan obeys, the page notwithstanding.
#[test]
fn a_file_can_out_specify_the_depth_the_page_gave() {
    let mut src = MemorySources::new();
    src.add(".apifox-helper.properties", "#max.deep=8\n");
    src.add("order/.apifox-helper.properties", "#max.deep=6\n");
    let page = Prefs { max_deep: Some(4.0), ..Default::default() };
    let cfg = Config::load_with(&src, &page);
    assert_eq!(cfg.features.max_deep, 8, "the root's file answers for the project, a module's does not");

    let mut src = MemorySources::new();
    src.add(".apifox-helper.properties", "#max.deep=lots\n");
    let cfg = Config::load_with(&src, &page);
    assert_eq!(cfg.features.max_deep, 4, "an unreadable depth leaves the page in charge");

    let mut src = MemorySources::new();
    src.add("order/.apifox-helper.properties", "#max.deep=6\n");
    let cfg = Config::load_with(&src, &Prefs::default());
    assert_eq!(cfg.features.max_deep, DEEPEST);
}

/// Someone who means to paste a file can paste one; the scan reads so far and says so once.
#[test]
fn a_pasted_file_is_read_only_so_far() {
    let text: String = (0..(LIMIT + 40)).map(|i| format!("ignore.field=f{i}\n")).collect();
    let src = MemorySources::new();
    let prefs = Prefs { rules: Some(text), ..Default::default() };
    let cfg = Config::load_with(&src, &prefs);
    assert_eq!(cfg.book.rules().len(), LIMIT, "the lines past the limit are not loaded");
    assert_eq!(cfg.issues.len(), 1, "{:?}", cfg.issues);
    assert_eq!(cfg.issues[0].rule, "config.lines");
    assert!(cfg.issues[0].message.starts_with("设置页自定义规则："), "{:?}", cfg.issues[0]);
}

/// The box arrives holding the official header as a template, and the host sends an untouched
/// setting as its default, so those lines run through the engine on every scan: they must answer
/// for nothing, `#max.deep` above all, lest the template silence the number the page carries.
#[test]
fn the_template_the_page_ships_answers_for_nothing() {
    let page: serde_json::Value = serde_json::from_str(include_str!("../settings.custom.json")).unwrap();
    let text = page["properties"]["rules"]["default"].as_str().unwrap();
    let prefs = Prefs { rules: Some(text.to_string()), ..Default::default() };
    let cfg = Config::load_with(&MemorySources::new(), &prefs);
    assert!(cfg.issues.is_empty(), "{:?}", cfg.issues);
    assert_eq!(cfg.features.max_deep, DEEPEST, "no depth in the template: the page stays in charge");
    assert!(cfg.book.rules().iter().all(|r| r.what().is_none()), "no line of the template decides anything");
    assert_eq!(
        cfg.book.notes().len(),
        3,
        "the three `#key=value` lines are known and inert, the header stays a comment"
    );
}
