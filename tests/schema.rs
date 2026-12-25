//! Reading a type as a model: which JSON a handler's type arrives as, and what the document has to
//! carry beside it. The tests read one type at a time, then ask what `components/schemas` came with it.

use code2api::config::Prefs;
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

/// The same read under the switches the 代码识别 page gives, with what the registry said beside it.
fn read_pref(files: &[(&str, &str)], prefs: &Prefs, written: &str, at: &str) -> (Value, Value, Vec<String>) {
    let mut src = MemorySources::new();
    for (path, text) in files {
        src.add(path, text);
    }
    let index = Index::scan_all(&src);
    let mut cfg = Config::load_with(&src, prefs);
    let classes = Classes::new(&index);
    let decl = classes.at(at).expect("the type the test declares");
    let mut registry = Registry::new(&classes, &mut cfg);
    let ty = parse_type_str(written, decl.file.kotlin).expect("a type the test writes");
    let one = registry.of(&ty, &Ctx::at(&decl));
    let notes = std::mem::take(&mut registry.notes);
    (one, registry.parts(), notes)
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
fn a_publisher_holds_the_type_it_carries() {
    let (one, parts) = read("Mono<User>", "com.x.Doc");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/User" }), "one answer waiting to arrive is that answer");
    let (many, _) = read("Flux<User>", "com.x.Doc");
    assert_eq!(many, json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" } }));
    assert!(parts["User"].get("properties").is_some(), "the model behind the publisher is filed as any other");
}

#[test]
fn the_concrete_mybatis_plus_page_answers_the_interface_it_implements() {
    let mut all = files();
    all.push((
        "m/src/main/java/com/x/Paging.java",
        "package com.x;\n\
         import com.baomidou.mybatisplus.extension.plugins.pagination.Page;\n\
         public class Paging { Page<User> rows; }\n",
    ));
    let (one, parts) = read_in(&all, "Page<User>", "com.x.Paging");
    assert_eq!(
        one["properties"]["records"],
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" } }),
        "the implementation class is the same page the interface describes, not an unresolved name"
    );
    assert_eq!(one["properties"]["total"], json!({ "type": "integer", "format": "int64" }));
    assert_eq!(one["properties"]["pages"], json!({ "type": "integer", "format": "int64" }));
    assert!(parts["User"].get("properties").is_some(), "the item type is still filed as a model");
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

/// The number the page gives is the number cut at, and a rules text out-specifies it all the way
/// down to the reader.
#[test]
fn the_depth_read_is_the_depth_cut_at() {
    let written = "R<R<R<R<User>>>>";
    let page = Prefs { max_deep: Some(3.0), ..Default::default() };
    let (far, parts, notes) = read_pref(&files(), &page, written, "com.x.Doc");
    assert_eq!(far["description"].as_str().unwrap(), "User：类型链超过 3 层，未继续展开");
    assert!(notes.iter().any(|n| n.contains("超过 3 层")), "said beside the field as well: {notes:?}");
    assert_eq!(parts, json!({}), "what the reader stopped following is not filed as a model");

    let rules = Prefs { max_deep: Some(3.0), rules: Some("#max.deep=2\n".into()), ..Default::default() };
    let (far, _, _) = read_pref(&files(), &rules, written, "com.x.Doc");
    assert_eq!(
        far["description"].as_str().unwrap(),
        "R<User>：类型链超过 2 层，未继续展开",
        "the page said three, the file said two, and the file was read"
    );
}

/// A class whose every field carries a Jackson opinion, and the two accessors that carry one too.
const DTO: &str = "m/src/main/java/com/x/Dto.java";

fn jackson(rules: Option<&'static str>) -> Vec<(&'static str, &'static str)> {
    let mut files = vec![
        (
            DTO,
            "package com.x;\n\
             import com.fasterxml.jackson.annotation.*;\n\
             /**\n\
              * 传输对象\n\
              */\n\
             @JsonIgnoreProperties({\"secret\"})\n\
             public class Dto {\n\
                 @JsonProperty(\"user_name\")\n\
                 private String name;\n\
                 @JsonProperty(value = \"age\", required = true)\n\
                 private Integer years;\n\
                 @JsonIgnore\n\
                 private String token;\n\
                 @JsonProperty(access = JsonProperty.Access.READ_ONLY)\n\
                 private String shown;\n\
                 @JsonPropertyDescription(\"编号\")\n\
                 private String code;\n\
                 @JsonFormat(shape = JsonFormat.Shape.STRING)\n\
                 private Long big;\n\
                 @JsonFormat(pattern = \"yyyy-MM-dd\")\n\
                 private java.time.LocalDateTime day;\n\
                 @DateTimeFormat(pattern = \"yyyy-MM-dd\")\n\
                 private java.time.LocalDateTime at;\n\
                 @DateTimeFormat(iso = DateTimeFormat.ISO.DATE_TIME)\n\
                 private java.time.LocalDate until;\n\
                 private String secret;\n\
                 private String pass;\n\
                 @JsonIgnore\n\
                 public String getPass() { return pass; }\n\
                 public void setPass(String pass) { this.pass = pass; }\n\
                 private String note;\n\
                 @JsonIgnore\n\
                 public void setNote(String note) {}\n\
                 public String getNote() { return note; }\n\
             }\n",
        ),
        (
            "m/src/main/java/com/x/Kind.java",
            "package com.x;\n\
             /**\n\
              *  kinds\n\
              */\n\
             public enum Kind {\n\
                 A(1), B(2);\n\
                 private final int code;\n\
                 Kind(int code) { this.code = code; }\n\
                 @JsonValue\n\
                 public int code() { return code; }\n\
             }\n",
        ),
        (
            "m/src/main/kotlin/com/x/Kt.kt",
            "package com.x\n\
             import com.fasterxml.jackson.annotation.*\n\
             class Kt {\n\
                 @get:JsonIgnore\n\
                 var inOnly: String? = null\n\
                 @set:JsonIgnore\n\
                 var outOnly: String? = null\n\
             }\n",
        ),
    ];
    if let Some(text) = rules {
        files.push(("m/.code2api.properties", text));
    }
    files
}

#[test]
fn jackson_decides_a_field_is_out_renamed_or_must_arrive() {
    let (_, parts) = read_in(&jackson(None), "Dto", "com.x.Dto");
    let props = parts["Dto"]["properties"].as_object().unwrap();
    assert_eq!(
        props.keys().collect::<Vec<_>>(),
        ["user_name", "age", "shown", "code", "big", "day", "at", "until", "pass", "note"],
        "`@JsonIgnore` on the field is out, `@JsonIgnoreProperties` is out, the rest keeps the name Jackson writes"
    );
    assert_eq!(parts["Dto"]["required"], json!(["age"]), "`required = true` is the only mark the source gave");
    assert_eq!(parts["Dto"]["description"], json!("传输对象"));
    assert_eq!(props["code"]["description"], json!("编号"), "a description written for Jackson counts");
    assert_eq!(props["shown"], json!({ "type": "string", "readOnly": true }));
}

#[test]
fn hiding_one_accessor_leaves_the_field_on_the_other_side() {
    let (_, parts) = read_in(&jackson(None), "Dto", "com.x.Dto");
    assert_eq!(
        parts["Dto"]["properties"]["pass"],
        json!({ "type": "string", "writeOnly": true }),
        "the getter is ignored, so the value only ever arrives"
    );
    assert_eq!(
        parts["Dto"]["properties"]["note"],
        json!({ "type": "string", "readOnly": true }),
        "the setter is ignored, so the value only ever goes out"
    );
}

#[test]
fn kotlin_use_site_targets_reach_the_side_they_name() {
    let (_, parts) = read_in(&jackson(None), "Kt", "com.x.Kt");
    let props = parts["Kt"]["properties"].as_object().unwrap();
    assert_eq!(props.keys().collect::<Vec<_>>(), ["inOnly", "outOnly"], "one side hidden is not the field hidden");
    assert_eq!(props["inOnly"]["writeOnly"], json!(true));
    assert_eq!(props["outOnly"]["readOnly"], json!(true));
}

#[test]
fn a_private_kotlin_property_is_not_part_of_the_json() {
    let files = vec![(
        "m/src/main/kotlin/com/x/Hold.kt",
        "package com.x\n\
         import com.fasterxml.jackson.annotation.*\n\
         class Hold(private val pattern: String = \"x\", val shown: String) {\n\
             private val cache = HashMap<String, Int>()\n\
             @JsonProperty(\"held\")\n\
             private val held: Int = 1\n\
             val label get() = shown\n\
         }\n",
    )];
    let (_, parts) = read_in(&files, "Hold", "com.x.Hold");
    let props = parts["Hold"]["properties"].as_object().unwrap();
    assert_eq!(
        props.keys().collect::<Vec<_>>(),
        ["pattern", "shown", "held"],
        "a private field nothing can read out is not in the JSON; one Jackson is named is"
    );
    assert_eq!(parts["Hold"]["required"], json!(["shown"]), "the constructor still takes the private value");
}

#[test]
fn a_companion_object_is_not_part_of_the_class_json() {
    let files = vec![(
        "m/src/main/kotlin/com/x/Out.kt",
        "package com.x\n\
         class Out(val a: String) {\n\
             companion object {\n\
                 const val HEX = \"^[0-9]+$\"\n\
                 val width: Int = 4\n\
             }\n\
         }\n",
    )];
    let (_, parts) = read_in(&files, "Out", "com.x.Out");
    assert_eq!(
        parts["Out"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["a"],
        "a companion holds the class's statics, and a serializer writes none of them out"
    );
}

/// A form whose fields say, in Bean Validation, what a request has to carry and how far it may go.
const FORM: &str = "m/src/main/java/com/x/Form.java";

fn checked_files() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            FORM,
            "package com.x;\n\
             import jakarta.validation.constraints.*;\n\
             import java.util.List;\n\
             public class Form {\n\
                 @NotBlank(message = \"名称必填\")\n\
                 private String title;\n\
                 @Size(max = 8)\n\
                 private String code;\n\
                 @Size(min = 1, max = 8)\n\
                 private List<String> items;\n\
                 @Min(1) @Max(10)\n\
                 private Integer speed;\n\
                 @Positive\n\
                 private Integer onMs;\n\
                 @Pattern(regexp = \"STATIC|OFF\")\n\
                 private String mode;\n\
                 @Pattern(regexp = Form.ANY)\n\
                 private String loose;\n\
                 @Email\n\
                 private String mail;\n\
                 @NotNull\n\
                 private Inner inner;\n\
                 @Size(max = 3)\n\
                 private Inner many;\n\
             }\n",
        ),
        ("m/src/main/java/com/x/Inner.java", "package com.x;\npublic class Inner { private String a; }\n"),
        (
            "m/src/main/kotlin/com/x/Ask.kt",
            "package com.x\n\
             import jakarta.validation.constraints.*\n\
             class Ask {\n\
                 @get:Min(1)\n\
                 @get:Max(10)\n\
                 var speed: Int? = null\n\
             }\n",
        ),
    ]
}

#[test]
fn validation_marks_a_field_required_and_bounds_the_value_it_accepts() {
    let (_, parts) = read_in(&checked_files(), "Form", "com.x.Form");
    let form = &parts["Form"];
    assert_eq!(form["required"], json!(["title", "inner"]), "only the `not null` marks say a request needs them");
    assert_eq!(form["properties"]["code"], json!({ "type": "string", "maxLength": 8 }));
    assert_eq!(
        form["properties"]["items"],
        json!({ "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 8 }),
        "`@Size` counts the items of a collection and the characters of a text"
    );
    assert_eq!(
        form["properties"]["speed"],
        json!({ "type": "integer", "format": "int32", "minimum": 1, "maximum": 10 })
    );
    assert_eq!(
        form["properties"]["onMs"],
        json!({ "type": "integer", "format": "int32", "minimum": 0, "exclusiveMinimum": true }),
        "3.0 spells an exclusive bound as a flag beside the number"
    );
    assert_eq!(form["properties"]["mode"]["pattern"], json!("STATIC|OFF"));
    assert!(form["properties"]["loose"].get("pattern").is_none(), "a regexp written as a constant is a name");
    assert_eq!(form["properties"]["mail"], json!({ "type": "string", "format": "email" }));
}

#[test]
fn a_constraint_on_a_referenced_type_has_nowhere_to_go() {
    let (_, parts) = read_in(&checked_files(), "Form", "com.x.Form");
    assert_eq!(
        parts["Form"]["properties"]["many"],
        json!({ "$ref": "#/components/schemas/Inner" }),
        "`@Size` says nothing about an object, so the reference stays alone"
    );
}

#[test]
fn a_kotlin_accessor_target_still_reaches_the_field() {
    let (_, parts) = read_in(&checked_files(), "Ask", "com.x.Ask");
    assert_eq!(
        parts["Ask"]["properties"]["speed"],
        json!({ "type": "integer", "format": "int32", "nullable": true, "minimum": 1, "maximum": 10 }),
        "`@get:Min` is written on the getter and belongs to the property"
    );
}

#[test]
fn a_format_turns_a_number_into_text_and_a_pattern_into_a_date() {
    let (_, parts) = read_in(&jackson(None), "Dto", "com.x.Dto");
    assert_eq!(
        parts["Dto"]["properties"]["big"],
        json!({ "type": "string" }),
        "`shape = STRING` is what the JSON holds"
    );
    assert_eq!(
        parts["Dto"]["properties"]["day"],
        json!({ "type": "string", "format": "date" }),
        "a pattern with no time in it is a day"
    );
    assert_eq!(
        parts["Dto"]["properties"]["at"],
        json!({ "type": "string", "format": "date" }),
        "`@DateTimeFormat` says the shape the same letters way"
    );
    assert_eq!(
        parts["Dto"]["properties"]["until"],
        json!({ "type": "string", "format": "date-time" }),
        "the `iso` keyword answers for a field too"
    );
}

#[test]
fn a_type_jackson_writes_as_one_value_is_that_value() {
    let (one, parts) = read_in(&jackson(None), "Kind", "com.x.Dto");
    assert_eq!(one, json!({ "type": "integer", "format": "int32" }), "the value method's own type is what arrives");
    assert!(parts.get("Kind").is_none(), "the enum itself never reaches the document");
}

#[test]
fn a_class_that_is_data_still_lists_the_names_it_allows() {
    let files = vec![(
        "m/src/main/java/com/x/State.java",
        "package com.x;\n\
         /**\n\
          * 状态\n\
          */\n\
         public enum State {\n\
             /**\n\
              * 启用\n\
              */\n\
             ON,\n\
             @JsonIgnore\n\
             OFF,\n\
             /**\n\
              * @ignore 已废弃\n\
              */\n\
             OLD\n\
         }\n",
    )];
    let (one, parts) = read_in(&files, "State", "com.x.State");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/State" }));
    assert_eq!(parts["State"], json!({ "type": "string", "enum": ["ON"], "description": "状态" }));
}

#[test]
fn the_rules_answer_for_what_jackson_left_out() {
    let rules = "field.type = com.x.Dto.code:java.util.List<String>\n\
                 field.readonly = com.x.Dto.day\n\
                 field.required = com.x.Dto.note\n\
                 class.alias = com.x.Dto:载荷\n";
    let (_, parts) = read_in(&jackson(Some(rules)), "Dto", "com.x.Dto");
    let dto = &parts["Dto"];
    assert_eq!(
        dto["properties"]["code"],
        json!({ "type": "array", "items": { "type": "string" }, "description": "编号" }),
        "the rule replaces the type; the Jackson description stays"
    );
    assert_eq!(dto["properties"]["day"]["readOnly"], json!(true));
    assert_eq!(dto["required"], json!(["age", "note"]));
    assert_eq!(dto["title"], json!("载荷"), "a name the key cannot hold is still the model's title");
}

#[test]
fn a_rule_can_put_back_what_the_source_struck_out() {
    let (_, parts) =
        read_in(&jackson(Some("ignore.field = com.x.Dto.pass\nallow.field = com.x.Dto.token\n")), "Dto", "com.x.Dto");
    let props = parts["Dto"]["properties"].as_object().unwrap();
    assert!(!props.contains_key("pass"), "`ignore.field` reaches the accessor-written name too");
    assert!(props.contains_key("token"), "`allow.field` outranks `@JsonIgnore`");
}

/// The two libraries Jackson is not: GSON renames with `@SerializedName` and admits with `@Expose`,
/// Fastjson writes the name, the direction, and a date's pattern in one `@JSONField`.
fn gsons() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "m/src/main/java/com/x/Box.java",
            "package com.x;\n\
             import com.google.gson.annotations.*;\n\
             public class Box {\n\
                 @SerializedName(\"box_name\")\n\
                 private String name;\n\
                 @SerializedName(value = \"\", alternate = {\"alias\", \"second\"})\n\
                 private String other;\n\
                 private String plain;\n\
             }\n",
        ),
        (
            "m/src/main/java/com/x/Case.java",
            "package com.x;\n\
             import com.google.gson.annotations.*;\n\
             public class Case {\n\
                 @Expose\n\
                 private String kept;\n\
                 @Expose(serialize = false)\n\
                 private String inbound;\n\
                 @Expose(deserialize = false)\n\
                 private String outbound;\n\
                 private String skipped;\n\
             }\n",
        ),
    ]
}

fn fastjson(fastjson2: bool) -> Vec<(&'static str, &'static str)> {
    let pkg = if fastjson2 { "com.alibaba.fastjson2.annotation.*" } else { "com.alibaba.fastjson.annotation.*" };
    vec![
        (
            "m/src/main/java/com/x/Row.java",
            format!(
                "package com.x;\n\
                 import {pkg};\n\
                 @JSONType(ignores = {{\"hidden\"}})\n\
                 public class Row {{\n\
                     @JSONField(name = \"row_no\")\n\
                     private String no;\n\
                     @JSONField(serialize = false)\n\
                     private String secret;\n\
                     @JSONField(deserialize = false)\n\
                     private String trace;\n\
                     @JSONField(format = \"yyyy-MM-dd HH:mm:ss\")\n\
                     private java.time.LocalDateTime at;\n\
                     private String hidden;\n\
                     private String plain;\n\
                 }}\n"
            )
            .leak(),
        ),
        (
            "m/src/main/java/com/x/Was.java",
            format!(
                "package com.x;\n\
                 import {pkg}.JSONField;\n\
                 public class Was {{\n\
                     private String secret;\n\
                     @JSONField(serialize = false)\n\
                     public void setSecret(String secret) {{}}\n\
                     public String getSecret() {{ return secret; }}\n\
                     private String trace;\n\
                     @JSONField(deserialize = false)\n\
                     public String getTrace() {{ return trace; }}\n\
                     public void setTrace(String trace) {{}}\n\
                 }}\n"
            )
            .leak(),
        ),
    ]
}

#[test]
fn gson_renames_a_field_and_takes_the_first_alternate_when_the_name_was_left_blank() {
    let (_, parts) = read_in(&gsons(), "Box", "com.x.Box");
    assert_eq!(
        parts["Box"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["box_name", "alias", "plain"],
        "an alternate list answers only in order, the way a reader meets the names"
    );
}

#[test]
fn expose_says_which_fields_a_class_means_and_which_direction_each_travels() {
    let (_, parts, notes) = read_pref(&gsons(), &Prefs::default(), "Case", "com.x.Case");
    assert_eq!(
        parts["Case"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["kept", "inbound", "outbound"],
        "a class written with `@Expose` at all keeps only the fields it marks"
    );
    assert_eq!(parts["Case"]["properties"]["inbound"]["writeOnly"], json!(true), "nothing goes out");
    assert_eq!(parts["Case"]["properties"]["outbound"]["readOnly"], json!(true), "nothing comes in");
    assert_eq!(notes, vec!["com.x.Case：只展开带 @Expose 的字段".to_string()], "the reader hears why a field is gone");
}

#[test]
fn fastjson_writes_the_name_the_direction_and_the_pattern_in_one_annotation() {
    let (_, parts) = read_in(&fastjson(false), "Row", "com.x.Row");
    assert_eq!(
        parts["Row"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["row_no", "secret", "trace", "at", "plain"],
        "`@JSONType(ignores)` strikes a name out the way `@JsonIgnoreProperties` does"
    );
    assert_eq!(parts["Row"]["properties"]["secret"]["writeOnly"], json!(true));
    assert_eq!(parts["Row"]["properties"]["trace"]["readOnly"], json!(true));
    assert_eq!(parts["Row"]["properties"]["at"], json!({ "type": "string", "format": "date-time" }));
}

#[test]
fn an_annotation_on_the_accessor_that_answers_the_other_direction_is_not_an_answer() {
    let (_, parts) = read_in(&fastjson(false), "Was", "com.x.Was");
    let props = parts["Was"]["properties"].as_object().unwrap();
    assert_eq!(
        props["secret"],
        json!({ "type": "string" }),
        "`serialize` is about writing out, so a setter says nothing"
    );
    assert_eq!(
        props["trace"],
        json!({ "type": "string" }),
        "and `deserialize` about reading in, so a getter says nothing"
    );
}

#[test]
fn the_newer_package_is_the_same_library() {
    let (_, parts) = read_in(&fastjson(true), "Row", "com.x.Row");
    assert_eq!(parts["Row"]["properties"]["row_no"], json!({ "type": "string" }));
    assert_eq!(parts["Row"]["properties"]["secret"]["writeOnly"], json!(true));
}

#[test]
fn a_library_switched_off_leaves_the_names_the_source_writes() {
    let (_, parts, _) = read_pref(&gsons(), &Prefs { gson: Some(false), ..Default::default() }, "Box", "com.x.Box");
    assert_eq!(
        parts["Box"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["name", "other", "plain"],
        "turning GSON off also turns its include-list off, so nothing disappears unexplained"
    );
    let (_, parts, _) = read_pref(&gsons(), &Prefs { gson: Some(false), ..Default::default() }, "Case", "com.x.Case");
    assert_eq!(parts["Case"]["properties"].as_object().unwrap().len(), 4);
    let (_, parts, _) =
        read_pref(&fastjson(false), &Prefs { fastjson: Some(false), ..Default::default() }, "Row", "com.x.Row");
    assert_eq!(
        parts["Row"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["no", "secret", "trace", "at", "hidden", "plain"],
        "an ignored name comes back and a renamed one goes with the switch"
    );
    assert_eq!(
        parts["Row"]["properties"]["at"],
        json!({ "type": "string", "format": "date-time" }),
        "the shape the type itself names"
    );
}

#[test]
fn turning_jackson_off_leaves_the_serializer_that_stays_on_to_speak() {
    let off = Prefs { jackson: Some(false), ..Default::default() };
    let (_, parts, _) = read_pref(&jackson(None), &off, "Dto", "com.x.Dto");
    let props = parts["Dto"]["properties"].as_object().unwrap();
    assert!(props.contains_key("token") && props.contains_key("secret"), "`@JsonIgnore` no longer answers");
    assert!(props.contains_key("name") && !props.contains_key("user_name"));
    assert_eq!(props["big"], json!({ "type": "integer", "format": "int64" }), "`shape = STRING` is Jackson's own");
    assert_eq!(props["at"]["format"], json!("date"), "`@DateTimeFormat` is Spring's, not Jackson's");
    let (one, parts, _) = read_pref(&jackson(None), &off, "Kind", "com.x.Dto");
    assert_eq!(
        one,
        json!({ "$ref": "#/components/schemas/Kind" }),
        "`@JsonValue` is unread, so the enum is its own model"
    );
    assert_eq!(parts["Kind"]["enum"], json!(["A", "B"]));
}

#[test]
fn turning_the_three_point_dialect_off_leaves_the_doc_comment_to_describe() {
    let (_, parts, _) =
        read_pref(&swagger(None), &Prefs { swagger3: Some(false), ..Default::default() }, "Spec", "com.x.Spec");
    let spec = &parts["Spec"];
    assert_eq!(spec["description"], json!("注释里的说明"), "what `@Schema` no longer says, the comment says");
    assert!(spec.get("title").is_none(), "`title` was the annotation's own");
    let props = spec["properties"].as_object().unwrap();
    assert!(props.contains_key("internal"), "`hidden = true` is unread, so the field stays in");
    assert!(props.contains_key("login") && !props.contains_key("user_name"), "the source names it");
    assert_eq!(props["id"], json!({ "type": "integer", "format": "int64" }), "no description, no example, no rewrite");
    assert!(spec.get("required").is_none(), "`requiredMode` is read by nobody here");
    assert_eq!(props["stamp"], json!({ "type": "integer", "format": "int64" }), "`implementation` no longer answers");
}

#[test]
fn turning_the_two_point_dialect_off_leaves_its_words_unread() {
    let (_, parts, _) =
        read_pref(&swagger(None), &Prefs { swagger2: Some(false), ..Default::default() }, "Old", "com.x.Old");
    let old = &parts["Old"];
    assert_eq!(
        old["properties"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["code", "tmp"],
        "`@ApiModelProperty(hidden = true)` is unread, and so is the name the model was filed under"
    );
    assert!(old.get("title").is_none() && old.get("description").is_none());
    assert_eq!(old["properties"]["code"], json!({ "type": "integer", "format": "int32" }));
    assert!(old.get("required").is_none());
}

#[test]
fn turning_validation_off_leaves_the_constraints_unwritten() {
    let (_, parts, _) =
        read_pref(&checked_files(), &Prefs { validation: Some(false), ..Default::default() }, "Form", "com.x.Form");
    let form = &parts["Form"];
    assert!(form.get("required").is_none(), "`@NotBlank` and `@NotNull` no longer say a request carries them");
    assert_eq!(form["properties"]["code"], json!({ "type": "string" }), "no length written");
    assert_eq!(form["properties"]["items"], json!({ "type": "array", "items": { "type": "string" } }));
    assert_eq!(form["properties"]["mode"], json!({ "type": "string" }), "a pattern the source wrote stays unwritten");
    assert_eq!(form["properties"]["mail"], json!({ "type": "string" }), "`@Email` names no format either");
}

#[test]
fn turning_paging_off_leaves_a_plugin_page_an_unread_name() {
    let mut all = files();
    all.push((
        "m/src/main/java/com/x/Paging.java",
        "package com.x;\n\
         import com.baomidou.mybatisplus.extension.plugins.pagination.Page;\n\
         import org.springframework.data.domain.PageImpl;\n\
         public class Paging { Page<User> rows; PageImpl<User> spring; }\n",
    ));
    let off = Prefs { paging: Some(false), ..Default::default() };
    let (one, parts, _) = read_pref(&all, &off, "Page<User>", "com.x.Paging");
    assert_eq!(
        one,
        json!({ "description": "com.baomidou.mybatisplus.extension.plugins.pagination.Page：项目里没有它的源码" }),
        "a page shape the scanner was told not to know stays a name, said rather than made up"
    );
    assert!(parts.get("PageUser").is_none());
    let (spring, _, _) = read_pref(&all, &off, "PageImpl<User>", "com.x.Paging");
    assert_eq!(
        spring["properties"]["content"],
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/User" } }),
        "Spring Data's page belongs to Spring, which is always read"
    );
}

#[test]
fn a_rule_can_say_what_a_type_arrives_as() {
    let mut files = files();
    files.push((
        "m/.code2api.properties",
        "class.type[com.x.Status]=java.lang.Integer\njson.rule.convert[java.lang.Long]=java.lang.String\n",
    ));
    let (state, parts) = read_in(&files, "User", "com.x.Doc");
    assert_eq!(state, json!({ "$ref": "#/components/schemas/User" }));
    assert_eq!(
        parts["User"]["properties"]["id"],
        json!({ "type": "string", "readOnly": true }),
        "`json.rule.convert` replaces the type wherever it was written"
    );
    let (state, parts) = read_in(&files, "Status", "com.x.Doc");
    assert_eq!(state, json!({ "type": "integer", "format": "int32" }), "`class.type` answers before the enum is read");
    assert!(parts.get("Status").is_none());
}

/// What the API annotations themselves say, in the 3.x and the 2.0 spelling.
const SPEC: &str = "m/src/main/java/com/x/Spec.java";

fn swagger(rules: Option<&'static str>) -> Vec<(&'static str, &'static str)> {
    let mut files = vec![
        (
            SPEC,
            "package com.x;\n\
             import io.swagger.v3.oas.annotations.media.Schema;\n\
             /**\n\
              * 注释里的说明\n\
              */\n\
             @Schema(name = \"Spec\", description = \"注解里的说明\", title = \"载荷\")\n\
             public class Spec {\n\
                 @Schema(description = \"编号\", example = \"7\", type = \"integer\", format = \"int64\")\n\
                 private Long id;\n\
                 @Schema(hidden = true)\n\
                 private String internal;\n\
                 /** 注释名字 */\n\
                 @Schema(name = \"user_name\", requiredMode = Schema.RequiredMode.REQUIRED, accessMode = Schema.AccessMode.READ_ONLY)\n\
                 private String login;\n\
                 @Schema(allowableValues = {\"A\", \"B\"}, minLength = 1, maxLength = 8)\n\
                 private String kind;\n\
                 @Schema(defaultValue = \"10\", minimum = \"1\", exclusiveMinimum = true, maximum = \"20\")\n\
                 private Integer size;\n\
                 @Schema(implementation = String.class, nullable = true)\n\
                 private Long stamp;\n\
                 private String held;\n\
             }\n",
        ),
        (
            "m/src/main/java/com/x/Old.java",
            "package com.x;\n\
             import io.swagger.annotations.*;\n\
             @ApiModel(value = \"旧版载荷\", description = \"2.0 写的说明\")\n\
             public class Old {\n\
                 @ApiModelProperty(value = \"编号\", required = true, dataType = \"string\", example = \"7\", allowableValues = \"1, 2, 3\")\n\
                 private Integer code;\n\
                 @ApiModelProperty(hidden = true)\n\
                 private String tmp;\n\
             }\n",
        ),
        (
            "m/src/main/kotlin/com/x/Sp.kt",
            "package com.x\n\
             import io.swagger.v3.oas.annotations.media.Schema\n\
             class Sp {\n\
                 @Schema(accessMode = Schema.AccessMode.READ_WRITE)\n\
                 val mode: String = \"a\"\n\
                 @io.swagger.v3.oas.annotations.media.Schema(name = \"备注\")\n\
                 val note: String? = null\n\
             }\n",
        ),
    ];
    if let Some(text) = rules {
        files.push(("m/.code2api.properties", text));
    }
    files
}

#[test]
fn an_api_annotation_says_what_the_field_is() {
    let (_, parts) = read_in(&swagger(None), "Spec", "com.x.Spec");
    let spec = &parts["Spec"];
    assert_eq!(spec["description"], "注解里的说明", "`@Schema(description)` is the author's own words");
    assert_eq!(spec["title"], "载荷");
    let props = spec["properties"].as_object().unwrap();
    assert!(!props.contains_key("internal"), "`@Schema(hidden = true)` is out of the model");
    assert_eq!(
        props["id"],
        json!({ "type": "integer", "format": "int64", "description": "编号", "example": 7 }),
        "an example written as text on an integer is the number"
    );
    assert_eq!(props["user_name"]["readOnly"], json!(true));
    assert_eq!(
        props.keys().collect::<Vec<_>>(),
        ["id", "user_name", "kind", "size", "stamp", "held"],
        "the renamed field keeps its place in the order the source wrote"
    );
    assert_eq!(spec["required"], json!(["user_name"]), "`requiredMode = REQUIRED`");
    assert_eq!(
        props["kind"],
        json!({ "type": "string", "enum": ["A", "B"], "minLength": 1, "maxLength": 8 }),
        "the values the source lists and the length it allows"
    );
    assert_eq!(
        props["size"],
        json!({ "type": "integer", "format": "int32", "default": 10, "minimum": 1, "exclusiveMinimum": true, "maximum": 20 }),
    );
    assert_eq!(props["stamp"], json!({ "type": "string", "nullable": true }), "`implementation = String.class`");
}

#[test]
fn a_2_0_annotation_still_describes_the_field() {
    let (_, parts) = read_in(&swagger(None), "Old", "com.x.Old");
    let old = &parts["Old"];
    assert_eq!(old["title"], "旧版载荷", "`@ApiModel(value)` names it, which the key cannot hold");
    assert_eq!(old["description"], "2.0 写的说明");
    assert_eq!(
        old["properties"]["code"],
        json!({ "type": "string", "description": "编号", "example": "7", "enum": ["1", "2", "3"] }),
        "`dataType` moves it to text, so the allowed values stay text too"
    );
    assert_eq!(old["required"], json!(["code"]));
    assert!(old["properties"].get("tmp").is_none());
}

#[test]
fn an_access_mode_written_on_the_class_answers_both_sides() {
    let (_, parts) = read_in(&swagger(None), "Sp", "com.x.Sp");
    let sp = &parts["Sp"];
    assert_eq!(
        sp["properties"]["mode"],
        json!({ "type": "string" }),
        "READ_WRITE says the field is written as well as read, so the `val` does not make it read-only"
    );
    assert_eq!(
        sp["properties"]["备注"],
        json!({ "type": "string", "nullable": true, "readOnly": true }),
        "a fully qualified annotation use is still the annotation, and `name` renames the key"
    );
    assert!(sp["properties"].get("note").is_none());
}

#[test]
fn the_rules_still_answer_above_the_annotation() {
    let rules = "field.name[com.x.Spec.login]=账号\nfield.type[com.x.Spec.size]=java.lang.String\nignore.field=held\n";
    let (_, parts) = read_in(&swagger(Some(rules)), "Spec", "com.x.Spec");
    let spec = &parts["Spec"];
    assert!(spec["properties"].get("账号").is_some(), "{:?}", spec["properties"]);
    assert!(spec["properties"].get("user_name").is_none(), "`field.name` is the name the document uses");
    assert_eq!(
        spec["properties"]["size"],
        json!({ "type": "string", "default": "10" }),
        "a rule that makes the field text leaves the number bounds it was written with behind"
    );
    assert!(spec["properties"].get("held").is_none());
}

#[test]
fn a_class_that_is_hidden_never_reaches_the_document() {
    let files = vec![
        ("m/src/main/java/com/x/Carries.java", "package com.x;\npublic class Carries { private Hidden hole; }\n"),
        (
            "m/src/main/java/com/x/Hidden.java",
            "package com.x;\nimport io.swagger.v3.oas.annotations.media.Schema;\n@Schema(hidden = true)\npublic class Hidden { private String a; }\n",
        ),
    ];
    let (one, parts) = read_in(&files, "Hidden", "com.x.Carries");
    assert_eq!(one["description"], "com.x.Hidden：源码把它标为隐藏，不展开");
    assert!(one.get("type").is_none(), "nothing is known about its shape, so none is claimed");
    assert!(parts.get("Hidden").is_none(), "a type the source hides is not filed as a model");
}

/// A page type the project writes as an interface: the fields it names are what the JSON carries. A
/// marker interface and a service hold nothing, and filing them would claim an empty object.
#[test]
fn an_interface_with_something_to_read_becomes_a_model() {
    let files = vec![(
        "m/src/main/kotlin/com/x/Shapes.kt",
        "package com.x\n\
             interface Held {\n\
                 val records: List<Item>\n\
                 val total: Long\n\
             }\n\
             interface Marker\n\
             interface Uses : Held\n\
             class Item { var name: String? = null }\n",
    )];
    let (one, parts) = read_in(&files, "Held", "com.x.Item");
    assert_eq!(one, json!({ "$ref": "#/components/schemas/Held" }));
    assert_eq!(
        parts["Held"],
        json!({
            "type": "object",
            "properties": {
                "records": { "type": "array", "items": { "$ref": "#/components/schemas/Item" }, "readOnly": true },
                "total": { "type": "integer", "format": "int64", "readOnly": true },
            },
            "required": ["records", "total"],
        }),
        "a `val` is written by the serializer and never read back"
    );
    let (inherited, _) = read_in(&files, "Uses", "com.x.Item");
    assert_eq!(inherited, json!({ "$ref": "#/components/schemas/Uses" }), "what it extends counts too");
    let (bare, notes) = (read_in(&files, "Marker", "com.x.Item").0, read_in(&files, "Marker", "com.x.Item").1);
    assert_eq!(bare, json!({ "description": "com.x.Marker：接口，没有字段可读" }), "nothing to read says nothing");
    assert!(notes.as_object().is_some_and(|held| !held.contains_key("Marker")));
}
