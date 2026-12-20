//! Reader tests: the three failures reported against the previous plugin are pinned here.

use code2api::lang::parse;

fn class(src: &str, kotlin: bool) -> code2api::lang::ClassDecl {
    let m = parse("T", src, kotlin);
    assert!(m.issues.is_empty(), "issues: {:?}", m.issues);
    m.classes.into_iter().next().expect("one class")
}

fn prop<'a>(c: &'a code2api::lang::ClassDecl, name: &str) -> &'a code2api::lang::PropDecl {
    c.props()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("no property {name}: {:?}", c.props().map(|p| &p.name).collect::<Vec<_>>()))
}

#[test]
fn java_controller_keeps_routes_and_docs() {
    let src = r#"
package com.demo.user;

import org.springframework.web.bind.annotation.*;

/**
 * 用户接口。
 * 提供查询与更新。
 */
@RestController
@RequestMapping("/api/user")
public class UserController {
    /** 按 ID 查询. */
    @GetMapping("/{id}")
    public User get(@PathVariable("id") Long id) {
        return service.find(id);
    }

    /**
     * 更新用户
     * @ignore 内部接口，不对外
     */
    @PostMapping
    public User update(@RequestBody User body) { return body; }

    /** 内部方法 */
    @Deprecated
    private void cleanup() {}
}
"#;
    let m = parse("UserController.java", src, false);
    assert!(m.issues.is_empty(), "issues: {:?}", m.issues);
    assert_eq!(m.package, "com.demo.user");
    let c = m.classes.into_iter().next().unwrap();
    assert_eq!(c.name, "UserController");
    assert_eq!(c.summary(), Some("用户接口。"));
    assert!(c.has_ann("RequestMapping"));
    assert_eq!(c.ann("RequestMapping").unwrap().str_arg("value").as_deref(), Some("/api/user"));
    assert_eq!(c.fns().count(), 3);

    let get = c.fns().find(|f| f.name == "get").unwrap();
    assert_eq!(get.ret.as_ref().unwrap().simple(), "User");
    assert_eq!(get.params.len(), 1);
    assert_eq!(get.params[0].name.as_deref(), Some("id"));
    assert_eq!(get.params[0].ty.as_ref().unwrap().simple(), "Long");
    assert_eq!(get.params[0].ann("PathVariable").unwrap().str_arg("value").as_deref(), Some("id"));
    assert_eq!(get.summary(), Some("按 ID 查询."));

    let update = c.fns().find(|f| f.name == "update").unwrap();
    assert!(update.is_ignored(), "@ignore must drop the operation");
    assert_eq!(update.doc.as_ref().unwrap().ignore_reason(), Some("内部接口，不对外"));
    assert!(update.params[0].has_ann("RequestBody"));
}

#[test]
fn java_field_and_getter_form_one_property() {
    let src = r#"
public class User {
    /** 用户名 */
    @JsonProperty("user_name")
    private String name;
    private Integer age;

    public String getName() { return name; }
    public void setAge(Integer age) { this.age = age; }
    public String getFullName() { return name + age; }
}
"#;
    let c = class(src, false);
    let name = prop(&c, "name");
    assert_eq!(name.ty.as_ref().unwrap().simple(), "String");
    assert!(name.getter && !name.setter);
    assert_eq!(name.getter_anns.len(), 0, "the field keeps its own annotations");
    assert_eq!(name.anns[0].str_arg("value").as_deref(), Some("user_name"));
    assert_eq!(name.summary(), Some("用户名"));

    let age = prop(&c, "age");
    assert!(age.setter && !age.getter);

    // No backing field: the accessor alone defines the property.
    let full = prop(&c, "fullName");
    assert!(full.from_accessor);
    assert_eq!(full.ty.as_ref().unwrap().simple(), "String");
    assert_eq!(c.props().count(), 3, "getFullName must not also appear as a method-only member");
}

/// The reported Kotlin failure: a property whose value comes from `get()`.
#[test]
fn kotlin_property_with_explicit_getter() {
    let src = r#"
data class User(
    val id: Long,
    var name: String,
) {
    val level: Int
        get() = id.toInt()

    val label: String = "u"
        get() = field + name

    var token: String
        private set

    val computed get() = id * 2

    @get:JsonIgnore
    val secret: String = "s"
}
"#;
    let c = class(src, true);
    assert_eq!(c.kind, code2api::lang::jvm::ClassKind::Class);
    assert!(c.mods.iter().any(|m| m == "data"));

    assert_eq!(prop(&c, "id").ty.as_ref().unwrap().simple(), "Long");
    assert!(prop(&c, "id").constructor);
    assert!(prop(&c, "id").readonly);
    assert!(!prop(&c, "name").readonly, "var is writable");
    assert!(prop(&c, "name").setter);

    let level = prop(&c, "level");
    assert_eq!(level.ty.as_ref().unwrap().simple(), "Int", "declared type of a get() property");
    assert!(level.getter);
    assert_eq!(level.getter_body.as_deref(), Some("id.toInt()"));

    let label = prop(&c, "label");
    assert_eq!(label.initializer.as_deref(), Some("\"u\""));
    assert_eq!(label.getter_body.as_deref(), Some("field + name"));

    let token = prop(&c, "token");
    assert_eq!(token.ty.as_ref().unwrap().simple(), "String");
    assert!(token.setter, "private set is still a setter");

    // `val computed get() = id * 2` has no written type: never invented.
    let computed = prop(&c, "computed");
    assert!(computed.ty.is_none());
    assert!(computed.getter);

    let secret = prop(&c, "secret");
    assert!(secret.getter_anns.iter().any(|a| a.is("JsonIgnore")));
}

/// The reported ignore-rule failure: the properties file grammar.
#[test]
fn enum_constants_and_nested_types() {
    let src = r#"
public enum Status {
    /** 正常 */
    OK(1, "ok"),
    @Deprecated
    FAIL(0, "fail");

    private final int code;
    private final String text;

    Status(int code, String text) { this.code = code; this.text = text; }

    public int getCode() { return code; }

    public static class Extra {
        public String note;
    }
}
"#;
    let c = class(src, false);
    assert_eq!(c.consts.len(), 2);
    assert_eq!(c.consts[0].name, "OK");
    assert_eq!(c.consts[0].summary(), Some("正常"));
    assert_eq!(c.consts[1].name, "FAIL");
    assert!(c.consts[1].anns[0].is("Deprecated"));
    assert_eq!(c.props().count(), 2, "code and text; getCode() marks `code` readable");
    assert!(prop(&c, "code").getter);
    assert_eq!(c.nested.len(), 1);
    assert_eq!(c.nested[0].name, "Extra");
}

#[test]
fn generics_and_kotlin_types() {
    let src = r#"
class Page<T>(val records: List<T>) {
    val total: Long = 0
    fun <R> map(transform: (T) -> R): Page<R> = Page(records.map(transform))
}
"#;
    let c = class(src, true);
    let records = prop(&c, "records");
    let ty = records.ty.as_ref().unwrap();
    assert_eq!(ty.simple(), "List");
    assert_eq!(ty.args()[0].simple(), "T");
    let map = c.fns().find(|f| f.name == "map").unwrap();
    assert_eq!(map.type_params, vec!["R".to_string()]);
    assert_eq!(map.ret.as_ref().unwrap().display(), "Page<R>");
    assert_eq!(map.params[0].ty.as_ref().unwrap().display(), "(T) -> R");
}

#[test]
fn several_types_in_one_kotlin_file_stay_separate() {
    let src = r#"
package com.x

data class A(val a: String)

/**
 * b
 */
@NoArg
data class B(
    var b: Int = 0,
    var c: String? = null
)

class C {
    fun d() {}
}
"#;
    let model = parse("m/src/main/kotlin/com/x/Views.kt", src, true);
    assert_eq!(
        model.classes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["A", "B", "C"],
        "a class that ends at its primary constructor ends there, not at the next brace in the file"
    );
    assert_eq!(prop(&model.classes[1], "b").ty.as_ref().unwrap().display(), "Int");
    assert_eq!(prop(&model.classes[1], "b").initializer.as_deref(), Some("0"));
    assert_eq!(model.classes[1].doc.as_ref().unwrap().summary, "b");
    assert!(model.classes[2].fns().any(|f| f.name == "d"), "the next class is still parsed whole");
}

#[test]
fn broken_source_is_data_not_a_crash() {
    let src = "public class Broken { public void a( { \n /** unterminated";
    let m = parse("Broken.java", src, false);
    assert_eq!(m.classes.len(), 1);
    assert!(!m.issues.is_empty(), "a broken file must report issues");
}

#[test]
fn lexer_tracks_utf16_columns_and_doc_runs() {
    use code2api::lang::lexer::{Kind, lex};
    let src = "/// 第一行\n/// 第二行\nfun 中文() = 1\n";
    let l = lex(src, true);
    assert_eq!(l.docs.len(), 1, "consecutive /// lines are one doc block");
    let f = l.ts.iter().find(|t| t.kind == Kind::Ident).unwrap();
    assert_eq!(f.doc, Some(0));
    let name = l.ts.iter().find(|t| t.text == "中文").unwrap();
    assert_eq!(name.col, 4, "`fun ` is four UTF-16 units");
    assert_eq!(name.line, 2);

    // An emoji is one character but two UTF-16 units, which is what the host counts.
    let l = lex("val a = \"😀\"; val b = 1\n", true);
    let b = l.ts.iter().rev().find(|t| t.text == "b").unwrap();
    assert_eq!(b.col, 18);
}

#[test]
fn lexer_reads_annotation_targets_and_raw_strings() {
    use code2api::lang::lexer::{Kind, lex};
    let src = "@get:JsonIgnore\nval a = \"\"\"x\"\"\"\n";
    let l = lex(src, true);
    let ann = l.ts.iter().find(|t| t.kind == Kind::Ann).unwrap();
    assert_eq!(ann.text, "JsonIgnore");
    assert_eq!(ann.target, Some("get"));
    let s = l.ts.iter().find(|t| t.kind == Kind::Str).unwrap();
    assert_eq!(s.text, "\"\"\"x\"\"\"");
}

#[test]
fn kotlin_nested_block_comments() {
    use code2api::lang::lexer::lex;
    let src = "/* a /* b */ c */ fun f() {}\n";
    let l = lex(src, true);
    assert!(l.issues.is_empty(), "/* /* */ */ closes at the outer star-slash");
    assert!(l.ts.iter().any(|t| t.text == "f"));
}

/// The reported Kotlin failure: a constructor property written with a visibility modifier.
#[test]
fn kotlin_constructor_properties_carry_a_modifier() {
    let src = "class Hold(private val pattern: String = \"x\", @set:Internal var code: Int, internal val note: String? = null)\n";
    let c = class(src, true);
    assert_eq!(c.props().count(), 3, "a modifier in front of `val` is still one property");
    let pattern = prop(&c, "pattern");
    assert!(pattern.constructor);
    assert_eq!(pattern.ty.as_ref().unwrap().display(), "String");
    assert_eq!(pattern.initializer.as_deref(), Some("\"x\""));
    assert!(pattern.readonly, "`val` cannot be written back");
    assert_eq!(prop(&c, "code").ty.as_ref().unwrap().display(), "Int");
    assert!(prop(&c, "code").setter, "`var` stays writable");
    assert_eq!(prop(&c, "note").ty.as_ref().unwrap().display(), "String?");
}

/// The reported Kotlin failure: a companion object read as part of the class that holds it.
#[test]
fn kotlin_companion_object_holds_its_own_members() {
    let src = "class Out(val a: String) {\n\
                   /**\n\
                    * 颜色形状\n\
                    */\n\
                   companion object {\n\
                       const val HEX = \"^[0-9]+$\"\n\
                       val width = 4\n\
                       fun of(a: String) = Out(a)\n\
                   }\n\
               }\n";
    let c = class(src, true);
    assert_eq!(
        c.props().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the companion's constants are not the class's JSON fields"
    );
    assert_eq!(c.nested.len(), 1);
    let companion = &c.nested[0];
    assert_eq!(companion.name, "Companion");
    assert_eq!(companion.props().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["HEX", "width"]);
    assert!(companion.fns().any(|f| f.name == "of"), "and its functions stay with it");
}

/// The reported Kotlin failure: doc text that keeps the comment's own paragraph markers.
#[test]
fn a_doc_paragraph_marker_is_not_part_of_the_text() {
    let src = "public class A {\n\
                   /**\n\
                    * 一。\n\
                    *\n\
                    * 二段\n\
                    *  \n\
                    * 三段\n\
                    */\n\
                   private String a;\n\
               }\n";
    let c = class(src, false);
    let doc = prop(&c, "a").doc.clone().expect("the comment on the field");
    assert_eq!(doc.summary, "一。");
    assert_eq!(doc.describe(), "一。\n\n二段\n\n三段", "the `*` that only marks a new paragraph is dropped");
}
/// The shape `eairp`'s services are written in: functions named without bodies, one per line. The
/// clause after a bodyless `fun` reached into the declaration below it and dropped every other one.
#[test]
fn a_kotlin_interface_keeps_every_bodyless_member() {
    let src = "package com.x\n\
               interface S {\n\
                   fun a(): String\n\
                   fun b(): Int\n\
                   fun c(): Long\n\
               }\n";
    let c = class(src, true);
    assert_eq!(c.fns().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    assert_eq!(
        c.fns().map(|f| f.ret.clone().map(|t| t.display()).unwrap_or_default()).collect::<Vec<_>>(),
        ["String", "Int", "Long"],
        "each one keeps the type it declares"
    );
}

/// The reported Kotlin shape: a data class documents each component above it, the way it documents a
/// property in the body. Only the body's comments reached the model.
#[test]
fn a_data_class_documents_the_parameters_of_its_constructor() {
    let src = "package com.x\n\
               @NoArg\n\
               data class Query(\n\
                   /**\n\
                    * 主键\n\
                    */\n\
                   var id: Long? = null,\n\
                   /** 名称 */\n\
                   var name: String? = null,\n\
               ) {\n\
                   /** 页码 */\n\
                   var pageNum: Int = 1\n\
               }\n";
    let c = class(src, true);
    assert_eq!(prop(&c, "id").summary(), Some("主键"));
    assert_eq!(prop(&c, "name").summary(), Some("名称"), "a one-line comment says as much as a block");
    assert_eq!(prop(&c, "pageNum").summary(), Some("页码"), "as one written in the body");
}
