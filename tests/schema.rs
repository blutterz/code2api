//! Reading a type as a model: which JSON a handler's type arrives as, and what the document has to
//! carry beside it. The tests read one type at a time, then ask what `components/schemas` came with it.

use code2api::lang::typeexpr::parse_type_str;
use code2api::resolve::{Classes, Config, Index, MemorySources};
use code2api::schema::{Ctx, Registry};
use serde_json::{Value, json};

/// The user list these tests describe: a Java class with a doc comment, a getter-only field, an
/// inherited id, and an enum it points at.
const MODEL: &str = "m/src/main/java/com/x/User.java";
const CONTROLLER: &str = "m/src/main/java/com/x/Doc.java";

fn files() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            CONTROLLER,
            "package com.x;\n\
             import java.util.*;\n\
             public class Doc {\n\
                 String plain; List<String> tags; Set<User> owners; Map<String, User> byName;\n\
                 User[] array; Optional<User> maybe; Page<User> page; R<User> wrapped; Nested deep;\n\
                 Unknown gone; Object any; byte[] blob; java.time.LocalDate day; UUID key; BigDecimal sum;\n\
                 long count; boolean live; MultipartFile upload; Status state;\n\
             }\n",
        ),
        (
            MODEL,
            "package com.x;\n\
             import java.util.List;\n\
             /**\n\
              * 系统用户\n\
              */\n\
             public class User extends BaseEntity {\n\
                 /** 登录名 */\n\
                 private String name;\n\
                 private String password;\n\
                 /** 好友 */\n\
                 private List<User> friends;\n\
                 public String getName() { return name; }\n\
                 public void setPassword(String password) { this.password = password; }\n\
             }\n",
        ),
        (
            "m/src/main/java/com/x/BaseEntity.java",
            "package com.x;\npublic class BaseEntity { private Long id; public Long getId() { return id; } }\n",
        ),
        (
            "m/src/main/java/com/x/Status.java",
            "package com.x;\n/** 状态 */\npublic enum Status { /** 启用 */ ON, OFF }\n",
        ),
        (
            "m/src/main/java/com/x/R.java",
            "package com.x;\npublic class R<T> { private int code; private T data; public T getData() { return data; } }\n",
        ),
        (
            "m/src/main/java/com/x/Nested.java",
            "package com.x;\npublic class Nested { private R<User> inner;\n    /**\n     * 带说明的一层\n     */\n    private R<User> noted;\n}\n",
        ),
        ("m/src/main/java/com/other/User.java", "package com.other;\npublic class User { private String email; }\n"),
    ]
}

/// One type read as the declaring class writes it, with the models it needed.
fn read(written: &str, at: &str) -> (Value, Value) {
    read_in(&files(), written, at)
}

fn read_in(files: &[(&str, &str)], written: &str, at: &str) -> (Value, Value) {
    let mut src = MemorySources::new();
    for (path, text) in files {
        src.add(path, text);
    }
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let classes = Classes::new(&index);
    let decl = classes.at(at).expect("the type the test declares");
    let mut registry = Registry::new(&classes, &mut cfg);
    let ty = parse_type_str(written, decl.file.kotlin).expect("a type the test writes");
    let one = registry.of(&ty, &Ctx::at(&decl));
    (one, registry.parts())
}

/// Several types through one registry, which is how the endpoints of one document share their models.
fn read_all(at: &str, written: &[&str]) -> (Vec<Value>, Value) {
    let mut src = MemorySources::new();
    for (path, text) in files() {
        src.add(path, text);
    }
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let classes = Classes::new(&index);
    let decl = classes.at(at).expect("the type the test declares");
    let ctx = Ctx::at(&decl);
    let mut registry = Registry::new(&classes, &mut cfg);
    let shapes = written
        .iter()
        .map(|w| registry.of(&parse_type_str(w, decl.file.kotlin).expect("a type the test writes"), &ctx))
        .collect();
    (shapes, registry.parts())
}

#[test]
fn a_class_becomes_one_model_that_every_use_points_at() {
    let (one, parts) = read("User", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/User" }));
    let user = &parts["User"];
    assert_eq!(user["type"], json!("object"));
    assert_eq!(user["description"], json!("系统用户"));
    assert_eq!(
        user["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["id", "name", "password", "friends"],
        "the inherited field first, then the class's own in the order it writes them"
    );
    assert_eq!(
        user["properties"]["name"],
        json!({ "type": "string", "description": "登录名", "readOnly": true }),
        "a getter writes it into the JSON and nothing reads it back"
    );
    assert_eq!(
        user["properties"]["friends"],
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" }, "description": "好友" }),
        "a type holding itself is a reference, not a second copy"
    );
}

#[test]
fn a_read_only_field_says_so_and_a_writable_one_does_not() {
    let (_, parts) = read("User", "com.x.Doc");
    assert_eq!(parts["User"]["properties"]["name"]["readOnly"], json!(true), "only a getter exists");
    assert!(parts["User"]["properties"]["password"].get("readOnly").is_none());
}

#[test]
fn containers_keep_their_item_type() {
    let cases = [
        ("List<String>", json!({ "type": "array", "items": { "type": "string" } })),
        ("String[]", json!({ "type": "array", "items": { "type": "string" } })),
        (
            "List<List<Integer>>",
            json!({ "type": "array", "items": { "type": "array", "items": { "type": "integer", "format": "int32" } } }),
        ),
        (
            "Map<String, User>",
            json!({ "type": "object", "additionalProperties": { "$ref": "#/components/schemas/User" } }),
        ),
        ("Optional<User>", json!({ "$ref": "#/components/schemas/User" })),
    ];
    for (written, want) in cases {
        let (one, parts) = read(written, "com.x.Doc");
        assert_eq!(one, want, "{written}");
        if written.contains("User") {
            assert!(parts.get("User").is_some(), "{written} still files the user it names");
        }
    }
}

#[test]
fn a_set_of_a_type_is_an_array_of_it_and_a_map_keys_are_free() {
    let (one, _) = read("Set<User>", "com.x.Doc");
    assert_eq!(one, json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" } }));
}

#[test]
fn scalars_keep_the_format_the_type_names() {
    let want = [
        ("String", json!({ "type": "string" })),
        ("long", json!({ "type": "integer", "format": "int64" })),
        ("boolean", json!({ "type": "boolean" })),
        ("BigDecimal", json!({ "type": "number" })),
        ("UUID", json!({ "type": "string", "format": "uuid" })),
        ("java.time.LocalDate", json!({ "type": "string", "format": "date" })),
        ("byte[]", json!({ "type": "array", "items": { "type": "integer", "format": "int32" } })),
        ("MultipartFile", json!({ "type": "string", "format": "binary" })),
        ("Object", json!({})),
    ];
    for (written, one) in want {
        assert_eq!(read(written, "com.x.Doc").0, one, "{written}");
    }
}

#[test]
fn an_enum_is_the_names_it_allows() {
    let (one, parts) = read("Status", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/Status" }));
    assert_eq!(parts["Status"], json!({ "type": "string", "enum": ["ON", "OFF"], "description": "状态" }));
}

#[test]
fn the_type_arguments_a_call_site_writes_are_put_back_in_place() {
    let (one, parts) = read("R<User>", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/RUser" }));
    assert_eq!(
        parts["RUser"]["properties"]["data"],
        json!({ "allOf": [{ "$ref": "#/components/schemas/User" }], "readOnly": true }),
        "the wrapper only reads the field out, so the reference travels inside allOf"
    );
    assert_eq!(parts["RUser"]["properties"]["code"], json!({ "type": "integer", "format": "int32" }));
    let (other, _) = read("R<String>", "com.x.Doc");
    assert_eq!(other, json!({ "$ref": "#/components/schemas/RString" }), "a second binding is a second model");
}

#[test]
fn a_generic_nested_inside_another_generic_is_still_answered() {
    let (one, parts) = read("Nested", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/Nested" }));
    assert_eq!(parts["Nested"]["properties"]["inner"], json!({ "$ref": "#/components/schemas/RUser" }));
    assert_eq!(
        parts["Nested"]["properties"]["noted"],
        json!({ "allOf": [{ "$ref": "#/components/schemas/RUser" }], "description": "带说明的一层" }),
        "a note beside a reference moves the reference inside allOf"
    );
    assert!(parts["RUser"].get("properties").is_some(), "the inner model is filed once for both fields");
}

#[test]
fn a_paged_library_type_keeps_its_item_type() {
    let (one, parts) = read("Page<User>", "com.x.Doc");
    assert_eq!(one["type"], json!("object"));
    assert_eq!(
        one["properties"]["content"],
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" } })
    );
    assert_eq!(one["properties"]["totalElements"], json!({ "type": "integer", "format": "int64" }));
    assert!(parts["User"].get("properties").is_some(), "the page is a name, the user is still a model");
}

#[test]
fn a_type_no_one_declares_says_so_instead_of_passing_as_a_shape() {
    let (one, parts) = read("Unknown", "com.x.Doc");
    assert_eq!(one, json!({ "description": "Unknown：项目里没有这个类型" }));
    assert_eq!(parts, json!({}));
}

#[test]
fn two_classes_of_the_same_name_get_two_models() {
    let files = vec![
        (
            "m/src/main/java/com/x/Pair.java",
            "package com.x;\npublic class Pair { private com.x.User a; private com.other.User b; }\n",
        ),
        ("m/src/main/java/com/x/User.java", "package com.x;\npublic class User { private String name; }\n"),
        ("m/src/main/java/com/other/User.java", "package com.other;\npublic class User { private String email; }\n"),
    ];
    let (_, parts) = read_in(&files, "Pair", "com.x.Pair");
    assert_eq!(parts["Pair"]["properties"]["a"], json!({ "$ref": "#/components/schemas/User" }));
    assert_eq!(parts["Pair"]["properties"]["b"], json!({ "$ref": "#/components/schemas/com.other.User" }));
    assert_eq!(parts["com.other.User"]["properties"]["email"], json!({ "type": "string" }));
}

#[test]
fn a_kotlin_class_requires_what_its_type_says_and_a_default_relaxes() {
    let files = vec![(
        "m/src/main/kotlin/com/x/Dto.kt",
        "package com.x\n\
         /**\n\
          * 入参\n\
          */\n\
         class Dto(val name: String, val note: String? = null, val items: List<Int> = emptyList())\n",
    )];
    let (_, parts) = read_in(&files, "Dto", "com.x.Dto");
    assert_eq!(parts["Dto"]["required"], json!(["name"]), "nullable and defaulted fields stay optional");
    assert_eq!(
        parts["Dto"]["properties"]["items"],
        json!({ "type": "array", "items": { "type": "integer", "format": "int32" } })
    );
    assert_eq!(parts["Dto"]["properties"]["note"]["type"], json!("string"));
    assert_eq!(parts["Dto"]["properties"]["note"]["nullable"], json!(true));
}

#[test]
fn the_rules_rename_and_drop_fields_before_the_model_is_written() {
    let mut files = files();
    files.push(("m/.code2api.properties", "ignore.field = password\nfield.name = name:loginName\n"));
    let (_, parts) = read_in(&files, "User", "com.x.Doc");
    let names = parts["User"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>();
    assert_eq!(names, ["id", "loginName", "friends"], "`ignore.field` and `field.name` both reach the model");
}

#[test]
fn a_doc_ignored_field_is_out_of_the_model() {
    let mut files = files();
    files.push((
        "m/src/main/java/com/x/Internal.java",
        "package com.x;\npublic class Internal {\n    /**\n     * @ignore 内部编号\n     */\n    private String secret;\n    private String shown;\n}\n",
    ));
    let (_, parts) = read_in(&files, "Internal", "com.x.Doc");
    assert_eq!(
        parts["Internal"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["shown"],
        "the tag on the field is enough to keep it out"
    );
}

#[test]
fn every_use_of_a_type_shares_one_model() {
    let (shapes, parts) = read_all("com.x.Doc", &["User", "List<User>", "R<User>", "Page<User>"]);
    assert_eq!(
        parts.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["RUser", "User"],
        "one entry per type, however many places named it"
    );
    assert_eq!(shapes[0], shapes[1]["items"], "the same reference, written the same way");
    assert_eq!(shapes[2], json!({ "$ref": "#/components/schemas/RUser" }));
    assert_eq!(shapes[3]["properties"]["content"]["items"], shapes[0]);
}

#[test]
fn a_deep_chain_is_followed_and_then_cut_with_a_said_reason() {
    let (one, parts) = read("R<R<R<User>>>", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/RRRUser" }));
    assert_eq!(parts["RRRUser"]["properties"]["data"]["allOf"][0], json!({ "$ref": "#/components/schemas/RRUser" }));
    assert!(parts["RRUser"].get("properties").is_some() && parts["RUser"].get("properties").is_some());

    let written = "R<R<R<R<R<R<R<R<R<R<R<User>>>>>>>>>>>";
    let (far, parts) = read(written, "com.x.Doc");
    assert_eq!(far["description"].as_str().unwrap(), "User：类型链超过 10 层，未继续展开", "it names where it stopped");
    assert_eq!(parts, json!({}), "what the reader stopped following is not filed as a model");
}
