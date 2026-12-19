//! The document an upload carries: only what the scanner is sure of, spelled the way the import
//! reader wants it — braces without their regular expressions, an unnamed mapping as a GET, and a
//! path it could not answer left out rather than invented.

use code2api::openapi::document;
use code2api::route::Route;
use serde_json::{Value, json};

fn route(path: &str, method: Option<&str>) -> Route {
    Route {
        framework: "Spring",
        file: "core/src/main/java/com/shop/OperatorController.java".to_string(),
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
    let foldered = document(&[route("/basic/operator/list", Some("GET"))], "shop", "后端/eairp").0["paths"].clone();
    // The tag stays the controller: a folder is where it is filed, not what it is called.
    assert_eq!(foldered["/basic/operator/list"]["get"]["tags"], json!(["OperatorController"]));
    assert_eq!(foldered["/basic/operator/list"]["get"]["x-apifox-folder"], json!("后端/eairp/OperatorController"));
}
