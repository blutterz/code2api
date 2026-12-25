//! The document an upload carries: only what the scanner is sure of, spelled the way the import
//! reader wants it — braces without their regular expressions, an unnamed mapping as a GET, and a
//! path it could not answer left out rather than invented.

use code2api::openapi::{document, with_models};
use code2api::resolve::{Classes, Config, Index, MemorySources};
use code2api::route::{Route, scan};
use serde_json::{Value, json};

fn route(path: &str, method: Option<&str>) -> Route {
    Route {
        framework: "Spring",
        file: "core/src/main/java/com/shop/OperatorController.java".to_string(),
        module: "core".to_string(),
        class: "com.shop.OperatorController".to_string(),
        function: "pageList".to_string(),
        method: method.map(str::to_string),
        path: path.to_string(),
        line: 5,
        summary: None,
        description: None,
        tags: Vec::new(),
        operation_id: None,
        deprecated: false,
        responses: Vec::new(),
        params: Vec::new(),
        headers: Vec::new(),
        consumes: Vec::new(),
        produces: Vec::new(),
        args: Vec::new(),
        returns: None,
        returns_in: None,
        unresolved: Vec::new(),
    }
}

fn paths(routes: &[Route]) -> Value {
    document(routes, "shop", "").0["paths"].clone()
}

#[test]
fn the_document_names_the_project_and_holds_one_entry_per_verb() {
    let doc =
        document(&[route("/basic/operator/pageList", Some("POST")), route("/basic/operator/list", None)], "shop", "").0;
    assert_eq!(doc["openapi"], json!("3.0.1"));
    assert_eq!(doc["info"]["title"], json!("shop"));
    assert!(doc["info"]["description"].as_str().is_some_and(|text| !text.is_empty()));
    let keys = doc["paths"].as_object().unwrap().keys().collect::<Vec<_>>();
    assert_eq!(
        keys,
        ["/basic/operator/pageList", "/basic/operator/list"],
        "the paths read in the order the controller declares their handlers"
    );
    assert!(doc["paths"]["/basic/operator/pageList"].get("post").is_some());
    // A mapping that answers any verb has no word in OpenAPI: the panel lists it as a GET, and so
    // does the document, rather than dropping the endpoint.
    assert_eq!(doc["paths"]["/basic/operator/list"].as_object().unwrap().keys().collect::<Vec<_>>(), ["get"]);
}

#[test]
fn an_operation_is_tagged_by_controller_and_named_after_the_handler() {
    let mut one = route("/basic/operator/pageList", Some("POST"));
    one.summary = Some("分页查询".to_string());
    let post = paths(&[one])["/basic/operator/pageList"]["post"].clone();
    assert_eq!(post["tags"], json!(["OperatorController"]));
    assert_eq!(post["x-apifox-folder"], json!("OperatorController"));
    assert_eq!(post["summary"], json!("分页查询"));
    assert_eq!(post["operationId"], json!("OperatorController.pageList"));
    // A handler with no doc comment is still named after itself rather than left blank.
    let bare = paths(&[route("/basic/operator/pageList", Some("POST"))])["/basic/operator/pageList"]["post"].clone();
    assert_eq!(bare["summary"], json!("pageList"));
}

#[test]
fn a_regular_expression_inside_a_placeholder_is_dropped() {
    let list = paths(&[route("/file/{id:\\d+}", Some("GET")), route("/file/{name:(a|b)}", Some("GET"))]);
    assert!(list.get("/file/{id}").is_some(), "got {list}");
    assert!(list.get("/file/{name}").is_some(), "got {list}");
    assert_eq!(
        list["/file/{id}"]["get"]["parameters"],
        json!([
            { "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }
        ])
    );
}

#[test]
fn a_path_that_was_never_answered_is_left_out_and_counted() {
    let routes = [route("/basic/operator/pageList", Some("POST")), route("${module.base}/silent", Some("POST"))];
    let (doc, skipped) = document(&routes, "shop", "");
    assert_eq!(doc["paths"].as_object().unwrap().keys().collect::<Vec<_>>(), ["/basic/operator/pageList"]);
    assert_eq!(skipped, ["POST ${module.base}/silent"]);
}

#[test]
fn a_verb_openapi_has_no_word_for_is_not_uploaded() {
    let (doc, skipped) = document(&[route("/subscribe", Some("SUBSCRIBE"))], "shop", "");
    assert_eq!(doc["paths"], json!({}));
    assert_eq!(skipped, ["SUBSCRIBE /subscribe"]);
}

#[test]
fn two_verbs_on_one_path_share_one_entry() {
    let list = paths(&[route("/basic/both", Some("GET")), route("/basic/both", Some("POST"))]);
    let both = &list["/basic/both"];
    assert_eq!(both.as_object().unwrap().keys().collect::<Vec<_>>(), ["get", "post"]);
    assert_eq!(both["get"]["summary"], json!("pageList"));
    assert_eq!(both["post"]["summary"], json!("pageList"));
}

#[test]
fn a_condition_becomes_a_parameter_and_force_makes_it_optional() {
    let mut with = route("/basic/operator/pageList", Some("POST"));
    with.params = vec!["tenant".to_string(), "version=2".to_string(), "bad name".to_string()];
    with.headers = vec!["X-Token".to_string()];
    let params = paths(&[with])["/basic/operator/pageList"]["post"]["parameters"].clone();
    assert_eq!(
        params,
        json!([
            { "name": "tenant", "in": "query", "required": true, "schema": { "type": "string" } },
            { "name": "version", "in": "query", "required": false, "schema": { "type": "string", "default": "2" } },
            { "name": "X-Token", "in": "header", "required": true, "schema": { "type": "string" } },
        ]),
        "the unusable condition is dropped: {params}"
    );
}

#[test]
fn content_types_are_read_from_the_mapping() {
    let mut sends = route("/basic/operator/add", Some("POST"));
    sends.consumes = vec!["multipart/form-data".to_string()];
    let mut answers = route("/basic/operator/export", Some("GET"));
    answers.produces = vec!["application/octet-stream".to_string()];
    let list = paths(&[sends, answers]);
    assert_eq!(list["/basic/operator/add"]["post"]["requestBody"]["content"], json!({ "multipart/form-data": {} }));
    assert_eq!(
        list["/basic/operator/export"]["get"]["responses"]["200"]["content"],
        json!({ "application/octet-stream": {} })
    );
    // A POST that says nothing about its answer: no content is claimed.
    let quiet = paths(&[route("/basic/operator/pageList", Some("POST"))]);
    assert_eq!(quiet["/basic/operator/pageList"]["post"]["responses"]["200"]["content"], json!({}));
    assert!(quiet["/basic/operator/pageList"]["post"].get("requestBody").is_none());
    // A GET that says nothing: a Spring handler answers JSON, and a reader expects that.
    let said = paths(&[route("/basic/operator/list", Some("GET"))]);
    assert_eq!(said["/basic/operator/list"]["get"]["responses"]["200"]["content"], json!({ "application/json": {} }));
}

#[test]
fn an_empty_scan_still_builds_a_document() {
    let (doc, skipped) = document(&[], "shop", "");
    assert_eq!(doc["paths"], json!({}));
    assert!(skipped.is_empty());
}

#[test]
fn every_controller_lands_under_the_folder_the_settings_name() {
    let foldered = document(&[route("/basic/operator/list", Some("GET"))], "shop", "后端/mall").0["paths"].clone();
    // The tag stays the controller: a folder is where it is filed, not what it is called.
    assert_eq!(foldered["/basic/operator/list"]["get"]["tags"], json!(["OperatorController"]));
    assert_eq!(foldered["/basic/operator/list"]["get"]["x-apifox-folder"], json!("后端/mall/OperatorController"));
}

/// A handler that takes a body, a query value, a path variable and an object of request fields, and
/// answers with a generic wrapper — the shapes a document has to name.
fn shaped() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/java/com/shop/OperatorController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/operator\")\n\
         public class OperatorController {\n\
             @PostMapping(\"add\")\n\
             public R<Long> add(@RequestBody OperatorBo bo, @RequestParam(defaultValue = \"1\") Integer page,\n\
                                @PathVariable String id, @ParameterObject OperatorQuery query) { return null; }\n\
             @PostMapping(\"upload\")\n\
             public void upload(@RequestPart MultipartFile file, @RequestPart String kind) { }\n\
             @GetMapping(\"gone\")\n\
             public Unknown gone(@RequestBody Mystery body) { return null; }\n\
         }\n",
    );
    src.add(
        "core/src/main/java/com/shop/OperatorBo.java",
        "package com.shop;\npublic class OperatorBo { private String name; private Long age; }\n",
    );
    src.add(
        "core/src/main/java/com/shop/OperatorQuery.java",
        "package com.shop;\npublic class OperatorQuery { private String keyword; }\n",
    );
    src.add(
        "core/src/main/java/com/shop/R.java",
        "package com.shop;\npublic class R<T> { private T data; private int code; }\n",
    );
    src
}

fn uploaded() -> (Value, Vec<String>) {
    let src = shaped();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let built = with_models(&routes, "shop", "", "", &Classes::new(&index), &mut cfg);
    (built.doc, built.notes)
}

#[test]
fn a_body_names_the_model_and_the_document_files_it() {
    let (doc, notes) = uploaded();
    assert!(
        !notes.iter().any(|note| note.contains("OperatorBo") || note.contains("RLong")),
        "the body and the answer were both read: {notes:?}"
    );
    let add = &doc["paths"]["/operator/add"]["post"];
    assert_eq!(
        add["requestBody"],
        json!({
            "required": true,
            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/OperatorBo" } } },
        }),
        "an argument the serializer decodes is a body, and the body is the model"
    );
    assert_eq!(
        doc["components"]["schemas"]["OperatorBo"],
        json!({
            "type": "object",
            "properties": { "name": { "type": "string" }, "age": { "type": "integer", "format": "int64" } },
        })
    );
    assert_eq!(
        add["responses"]["200"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/RLong" })
    );
    assert_eq!(
        doc["components"]["schemas"]["RLong"]["properties"]["data"],
        json!({ "type": "integer", "format": "int64" }),
        "the wrapper's type argument is read back into the class that declares it"
    );
}

#[test]
fn an_argument_becomes_the_parameter_the_request_sends_it_as() {
    let (doc, _) = uploaded();
    let params = doc["paths"]["/operator/add"]["post"]["parameters"].as_array().unwrap();
    let named = |want: &str| params.iter().find(|p| p["name"] == json!(want)).cloned().unwrap_or(Value::Null);
    assert_eq!(
        named("page"),
        json!({
            "name": "page", "in": "query", "required": false,
            "schema": { "type": "integer", "format": "int32", "default": 1 },
        }),
        "a parameter with a default is one a request may leave out"
    );
    assert_eq!(named("id"), json!({ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }));
    assert_eq!(
        named("keyword"),
        json!({ "name": "keyword", "in": "query", "required": false, "schema": { "type": "string" } }),
        "the object bound from request fields is listed as its own fields, not as one value"
    );
    assert!(named("query").is_null(), "the object itself is never a parameter");
}

#[test]
fn a_format_written_on_a_request_value_says_which_day_shape_it_is() {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/java/com/shop/DayController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/day\")\n\
         public class DayController {\n\
             @GetMapping(\"list\")\n\
             public String list(@RequestParam @DateTimeFormat(pattern = \"yyyy-MM-dd\") java.time.LocalDateTime from,\n\
                                @RequestParam @DateTimeFormat(iso = DateTimeFormat.ISO.DATE_TIME) java.time.LocalDate until,\n\
                                @RequestParam @JsonFormat(pattern = \"yyyy-MM-dd\") \
                                @DateTimeFormat(pattern = \"yyyy-MM-dd\") String twice) { return null; }\n\
         }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let built = with_models(&routes, "shop", "", "", &Classes::new(&index), &mut cfg);
    let params = built.doc["paths"]["/day/list"]["get"]["parameters"].as_array().unwrap();
    let named = |want: &str| params.iter().find(|p| p["name"] == json!(want)).cloned().unwrap_or(Value::Null);
    assert_eq!(
        named("from")["schema"],
        json!({ "type": "string", "format": "date" }),
        "a pattern without a time in it is a day, even on a type the source wrote as date-time"
    );
    assert_eq!(
        named("until")["schema"],
        json!({ "type": "string", "format": "date-time" }),
        "the iso keyword answers the shape the same as the letters do"
    );
    assert_eq!(
        named("twice")["schema"],
        json!({ "type": "string", "format": "date" }),
        "two formats saying the same thing on one value are still said once"
    );
}

#[test]
fn a_part_of_a_request_makes_it_multipart() {
    let (doc, _) = uploaded();
    let upload = &doc["paths"]["/operator/upload"]["post"];
    assert_eq!(
        upload["requestBody"]["content"],
        json!({
            "multipart/form-data": {
                "schema": {
                    "type": "object",
                    "properties": {
                        "file": { "type": "string", "format": "binary" },
                        "kind": { "type": "string" },
                    },
                    "required": ["file", "kind"],
                }
            }
        }),
        "a file among the parts is what says so"
    );
    assert_eq!(
        upload["responses"]["200"],
        json!({ "description": "成功", "content": {} }),
        "a handler that returns nothing claims no answer"
    );
}

#[test]
fn a_type_with_no_source_is_said_rather_than_invented() {
    let (doc, notes) = uploaded();
    let gone = &doc["paths"]["/operator/gone"]["get"];
    assert_eq!(
        gone["requestBody"]["content"]["application/json"]["schema"],
        json!({ "description": "Mystery：项目里没有这个类型" }),
        "the shape stays unknown, and the document says whose source was missing"
    );
    assert!(
        notes.contains(&"Mystery：项目里没有这个类型".to_string()),
        "the reader's reason reaches the uploader: {notes:?}"
    );
    assert!(
        notes.iter().any(|note| note.starts_with("Unknown：项目里没有这个类型")),
        "and the return type's too: {notes:?}"
    );
}

#[test]
fn a_document_without_a_class_table_claims_no_models() {
    let src = shaped();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let (doc, _) = document(&routes, "shop", "");
    assert!(doc.get("components").is_none(), "nothing was read, so nothing is filed");
    assert!(doc["info"]["description"].as_str().is_some_and(|text| text.contains("尚未包含")));
    let add = &doc["paths"]["/operator/add"]["post"];
    assert_eq!(
        add["requestBody"]["content"],
        json!({ "application/json": { "schema": {} } }),
        "the body is still there, its shape left blank rather than guessed"
    );
}

/// The document a Kotlin controller that only names its service call becomes: the answer is read from
/// the declaration the body calls, in that file, where its own names have their imports.
#[test]
fn a_handler_that_delegates_answers_with_the_type_the_service_writes() {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/kotlin/com/shop/AssetController.kt",
        "package com.shop\n\
         import org.springframework.web.bind.annotation.*\n\
         /**\n\
          * 固定资产表 前端控制器\n\
          */\n\
         @RestController\n\
         @RequestMapping(\"/asset\")\n\
         class AssetController(private val assetService: AssetService) {\n\
             /**\n\
              * 新增或修改资产\n\
              */\n\
             @PostMapping(\"addOrUpdate\")\n\
             fun addOrUpdate(@RequestBody assetDTO: AssetDTO) = assetService.addOrUpdate(assetDTO)\n\
         }\n",
    );
    src.add(
        "core/src/main/kotlin/com/shop/AssetService.kt",
        "package com.shop\n\
         interface AssetService {\n\
             fun addOrUpdate(assetDTO: AssetDTO): Wrapper<String>\n\
         }\n",
    );
    src.add("core/src/main/kotlin/com/shop/Wrapper.kt", "package com.shop\nclass Wrapper<T> { var data: T? = null }\n");
    src.add(
        "core/src/main/kotlin/com/shop/AssetDTO.kt",
        "package com.shop\nclass AssetDTO { var name: String? = null }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let built = with_models(&routes, "shop", "", "", &Classes::new(&index), &mut cfg);
    let add = &built.doc["paths"]["/asset/addOrUpdate"]["post"];
    assert_eq!(add["tags"], json!(["固定资产表 前端控制器"]), "the class comment names the group");
    assert_eq!(add["summary"], json!("新增或修改资产"));
    assert_eq!(
        add["responses"]["200"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/WrapperString" }),
        "the answer the service declares: {add}"
    );
    assert!(built.notes.is_empty(), "nothing had to be given up on: {:?}", built.notes);
}

/// A WebFlux handler, written with the same annotations Spring MVC uses: the document names what the
/// caller reads, so a Mono is the item inside it and a Flux is an array of that item.
#[test]
fn a_reactive_handler_answers_with_what_sits_in_the_publisher() {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/java/com/shop/ReviewController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         import org.springframework.web.server.ServerWebExchange;\n\
         import reactor.core.publisher.Flux;\n\
         import reactor.core.publisher.Mono;\n\
         @RestController\n\
         @RequestMapping(\"/reviews\")\n\
         public class ReviewController {\n\
             @GetMapping(\"/{id}\")\n\
             public Mono<Review> one(@PathVariable Long id, ServerWebExchange exchange) { return null; }\n\
             @GetMapping\n\
             public Flux<Review> list(@RequestParam String lang) { return null; }\n\
             @PostMapping\n\
             public Mono<Void> add(@RequestBody Mono<Review> body) { return null; }\n\
         }\n",
    );
    src.add(
        "core/src/main/java/com/shop/Review.java",
        "package com.shop;\npublic class Review { private String text; }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let built = with_models(&routes, "shop", "", "", &Classes::new(&index), &mut cfg);
    let one = &built.doc["paths"]["/reviews/{id}"]["get"];
    assert_eq!(
        one["responses"]["200"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/Review" }),
        "the publisher is not the answer, what it holds is: {one}"
    );
    assert_eq!(
        one["parameters"],
        json!([{ "name": "id", "in": "path", "required": true, "schema": { "type": "integer", "format": "int64" } }]),
        "the exchange is the container's, not the request's: {one}"
    );
    let list = &built.doc["paths"]["/reviews"]["get"];
    assert_eq!(
        list["responses"]["200"]["content"]["application/json"]["schema"],
        json!({ "type": "array", "items": { "$ref": "#/components/schemas/Review" } }),
        "a stream arrives as the array it streams: {list}"
    );
    let add = &built.doc["paths"]["/reviews"]["post"];
    assert_eq!(
        add["requestBody"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/Review" }),
        "a body the handler reads as a publisher is still that body: {add}"
    );
    assert_eq!(
        add["responses"]["200"],
        json!({ "description": "成功", "content": {} }),
        "a publisher holding nothing answers nothing: {add}"
    );
    assert!(built.notes.is_empty(), "reactor is a name the scanner knows: {:?}", built.notes);
}
