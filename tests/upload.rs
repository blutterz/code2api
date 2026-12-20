//! The upload as the user meets it: what the settings page says, the questions that are left, the
//! one request sent, and what the answer is worth. The token is only ever where the host puts it —
//! the plugin builds the header with the literal placeholder and never reads the secret.

use code2api::apifox::{check, choose_project, flat, forget_answers, named, upload};
use code2api::openapi::{Built, document};
use code2api::route::Route;
use openidea_plugin::{Error, HttpRequest, HttpResponse, host, mock::MockHost};
use serde_json::{Value, json};

const TOKEN: &str = "tok-1234567890";
const GRANTED: &[&str] = &["project.read", "storage", "secrets", "net:api.apifox.com"];
/// The opened project an upload belongs to: remembered answers are keyed by it.
const SCOPE: &str = "/home/dev/shop";

/// An upload over a document built without a class table: the questions, the request and the answer
/// are the same, and these tests are about nothing else.
fn send(routes: &[Route], title: &str) -> Result<String, Error> {
    send_at(SCOPE, routes, title)
}

fn send_at(scope: &str, routes: &[Route], title: &str) -> Result<String, Error> {
    upload(scope, routes, title, &mut |list, under, models| {
        let (mut doc, skipped) = document(list, title, under);
        // The models' own folder is written by `openapi`; here it is only said back, so a test can
        // see which answer the upload handed to the document builder.
        doc["info"]["x-test-models-under"] = json!(models);
        Built { doc, skipped, notes: Vec::new() }
    })
}

fn route(path: &str, method: &str) -> Route {
    Route {
        framework: "Spring",
        file: "core/src/main/java/com/shop/OperatorController.java".to_string(),
        module: "core".to_string(),
        class: "com.shop.OperatorController".to_string(),
        function: "pageList".to_string(),
        method: Some(method.to_string()),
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

fn routes() -> Vec<Route> {
    vec![route("/basic/operator/pageList", "POST"), route("/basic/operator/list", "GET")]
}

fn answered(answers: &[Option<&[&str]>]) -> MockHost {
    let mock = MockHost::install();
    let mock = mock.with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    for answer in answers {
        mock.answer_next_prompt(*answer);
    }
    mock
}

/// What Apifox answers the project list with, so the picker has rows: one numeric id as a number,
/// one as a string, one with no team.
const LIST: &str = r#"{"data":[
  {"id":1024,"name":"双本ERP","team":{"id":1,"name":"默认团队"}},
  {"id":"2048","name":"演示项目","description":"sample"}
]}"#;

fn projects_response() -> HttpResponse {
    HttpResponse { status: 200, headers: vec![], body: LIST.as_bytes().to_vec() }
}

/// Every fetch: the project list where the picker asks for one, `response` for the rest.
fn replies_with(mock: &MockHost, response: HttpResponse) {
    mock.on_fetch(move |request| {
        if request.url.ends_with("/api/v1/user-projects") {
            return Ok(projects_response());
        }
        Ok(response.clone())
    });
}

/// A fetch handler that has no projects to list: the id is left to type.
fn replies_without_list(mock: &MockHost, response: HttpResponse) {
    mock.on_fetch(move |request| {
        if request.url.ends_with("/api/v1/user-projects") {
            return Ok(HttpResponse { status: 500, headers: vec![], body: b"{}".to_vec() });
        }
        Ok(response.clone())
    });
}

/// The requests that carried a document, in order. The project list is the other one, and it is not
/// what these assertions are about.
fn imports(mock: &MockHost) -> Vec<HttpRequest> {
    mock.requests().into_iter().filter(|request| request.url.contains("import-openapi")).collect()
}

/// Every URL a run read, in order: which lists an upload needed is what its count is about.
fn urls(mock: &MockHost) -> Vec<String> {
    mock.requests().iter().map(|request| request.url.clone()).collect()
}

/// The same with answers written on the settings page. A question the page has answered is not
/// asked, so the prompts scripted here but never read are the proof it was skipped.
fn configured(prompts: &[Option<&[&str]>], settings: &[(&str, &str)]) -> MockHost {
    granted(prompts, settings, GRANTED)
}

/// [`configured`] with a capability list of its own: a private deployment is a second host the
/// user has to allow, and the mock refuses a request the plugin was not granted.
fn granted(prompts: &[Option<&[&str]>], settings: &[(&str, &str)], capabilities: &[&str]) -> MockHost {
    let mock = MockHost::install().with_capabilities(capabilities);
    mock.set_secret("apifox_token", TOKEN);
    for answer in prompts {
        mock.answer_next_prompt(*answer);
    }
    for (key, value) in settings {
        mock.set_setting(key, value);
    }
    mock
}

fn counters(created: u32, updated: u32, ignored: u32, failed: u32, errors: Value) -> HttpResponse {
    let body = json!({ "data": { "counters": {
        "endpointCreated": created, "endpointUpdated": updated, "endpointIgnored": ignored, "endpointFailed": failed,
    }, "errors": errors } });
    HttpResponse { status: 200, headers: vec![], body: body.to_string().into_bytes() }
}

const PROJECT: &[&str] = &["1024"];
const MERGE: &[&str] = &["AUTO_MERGE"];
const GO: &[&str] = &["go"];
const MOVED: &[&str] = &["MOVE"];
/// The questions a first upload asks: which project, then what to do with the interfaces that
/// already exist, then the data models, then the go-ahead. 接口位置改变时 is answered by the
/// setting's own default, so it is not asked.
const ASKS: [Option<&[&str]>; 4] = [Some(PROJECT), Some(MERGE), Some(MERGE), Some(GO)];

/// Where a remembered answer for `scope` is kept, as `apifox` names it.
fn chosen(scope: &str) -> String {
    format!("project@{}", scope.trim_start_matches('/'))
}

fn mode(scope: &str) -> String {
    format!("overwrite@{}", scope.trim_start_matches('/'))
}

/// Where the answer to 已存在的数据模型如何处理 is kept.
fn schema(scope: &str) -> String {
    format!("schema-overwrite@{}", scope.trim_start_matches('/'))
}

/// Where the answer to 接口位置改变时 is kept.
fn moved(scope: &str) -> String {
    format!("endpoint-moved@{}", scope.trim_start_matches('/'))
}

/// The name that goes with a remembered project id, so a question can say which project it means.
fn remembered_name(scope: &str) -> String {
    format!("project-name@{}", scope.trim_start_matches('/'))
}

/// Where every module's picked 目录/模块/分支 for a project is kept, as one table.
fn targets(scope: &str) -> String {
    format!("targets@{}", scope.trim_start_matches('/'))
}

#[test]
fn the_first_upload_asks_about_both_kinds_of_existing_data_and_sends_one_document() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(3, 1, 2, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 3、更新 1、跳过 2");

    let sent = imports(&mock).remove(0);
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");
    assert_eq!(sent.timeout_ms, Some(55_000));
    let header = |name: &str| sent.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    // The version Apifox documents as supported; an unknown one is answered 422 Invalid Parameter.
    assert_eq!(header("X-Apifox-Api-Version").as_deref(), Some("2024-03-28"));
    assert_eq!(header("Content-Type").as_deref(), Some("application/json"));
    // The host filled the placeholder it was given: proof the request asks for the token where the
    // IDE substitutes it, and that the plugin itself never had it.
    assert_eq!(header("Authorization").as_deref(), Some("Bearer tok-1234567890"));

    let body: Value = serde_json::from_slice(&sent.body.unwrap()).unwrap();
    assert_eq!(
        body["options"],
        json!({
            "endpointOverwriteBehavior": "AUTO_MERGE",
            "schemaOverwriteBehavior": "AUTO_MERGE",
            "prependBasePath": false,
            "updateFolderOfChangedEndpoint": false,
            "deleteUnmatchedResources": false,
        }),
        "a scan that missed a controller must never delete what it missed"
    );
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert_eq!(doc["info"]["title"], json!("shop"));
    let mut paths = doc["paths"].as_object().unwrap().keys().collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths, ["/basic/operator/list", "/basic/operator/pageList"], "both handlers ride in one document");

    // The answers are kept for this project, so the next run does not ask again.
    assert_eq!(mock.storage()[&chosen(SCOPE)], "1024");
    assert_eq!(mock.storage()[&mode(SCOPE)], "AUTO_MERGE");
    assert_eq!(mock.storage()[&schema(SCOPE)], "AUTO_MERGE", "the models were asked about apart");
    assert!(!mock.storage().contains_key(&moved(SCOPE)), "the setting answered it, so nothing was remembered");
    let task = &mock.tasks()[0];
    assert_eq!(task.title, "上传接口到 Apifox");
    assert_eq!(task.reports.last().unwrap().0, 4, "the progress reaches its end: {:?}", task.reports);
}

#[test]
fn remembered_answers_are_not_asked_again() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    // Only the go-ahead is scripted now: asking anything else would read a dismissed answer and
    // stop, and the upload would not have happened.
    mock.answer_next_prompt(Some(&["go"]));
    let asked = mock.requests().len();
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    // The first upload read the project list, the four lists a target is picked from, and sent the
    // document. The second had an answer for every question, so it only sent.
    assert_eq!(asked, 6, "the first run reads the project and the target lists: {:?}", urls(&mock));
    assert_eq!(mock.requests().len() - asked, 1, "the remembered run reads nothing but sends once");
    let sent = imports(&mock);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");
}

/// The project an upload goes to is not a setting: the page has one scope for every project, so an id
/// written there would file a different workspace's interfaces in it. It is read from Apifox instead.
#[test]
fn the_apifox_project_is_chosen_from_the_list_apifox_returns() {
    let mock = answered(&[Some(&["2048"]), Some(MERGE), Some(MERGE), Some(GO)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    let listed = mock.requests().remove(0);
    assert_eq!(listed.method, "GET");
    assert_eq!(listed.url, "https://api.apifox.com/api/v1/user-projects");
    let header = |name: &str| listed.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    assert_eq!(header("X-Apifox-Api-Version").as_deref(), Some("2024-03-28"));
    assert_eq!(header("Authorization").as_deref(), Some("Bearer tok-1234567890"));
    assert_eq!(header("X-Project-Id"), None, "the list is about every project this token reaches");
    assert_eq!(imports(&mock)[0].url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    assert_eq!(mock.storage()[&chosen(SCOPE)], "2048");
}

/// The project command: it lists again even when an answer is remembered, and dismissing the
/// pick leaves the remembered one in place. Each workspace keeps its own answer.
#[test]
fn choosing_the_project_again_relists_and_a_dismissed_pick_changes_nothing() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    host::storage::set(&chosen(SCOPE), "2048").unwrap();
    mock.on_fetch(|_| Ok(projects_response()));
    mock.answer_next_prompt(Some(&["1024"]));
    assert_eq!(choose_project(SCOPE).unwrap(), "本项目的接口上传到 Apifox 项目 「双本ERP」(1024)。");
    // The answer had to be one of the rows Apifox listed, so getting here is the proof they were
    // offered; the title names what was chosen before.
    assert_eq!(mock.storage()[&chosen(SCOPE)], "1024");
    assert_eq!(mock.storage()[&remembered_name(SCOPE)], "双本ERP", "the list is where the name comes from");

    mock.answer_next_prompt(None);
    assert_eq!(choose_project(SCOPE).unwrap(), "未更改，本项目仍上传到 Apifox 项目 「双本ERP」(1024)。");
    assert_eq!(mock.storage()[&chosen(SCOPE)], "1024");

    mock.answer_next_prompt(Some(&["1024"]));
    assert_eq!(choose_project("/home/dev/other").unwrap(), "本项目的接口上传到 Apifox 项目 「双本ERP」(1024)。");
    assert_eq!(mock.storage()[&chosen("/home/dev/other")], "1024", "each workspace keeps its own");
    assert_eq!(mock.storage()[&remembered_name("/home/dev/other")], "双本ERP");
}

#[test]
fn answers_are_remembered_per_opened_project() {
    let mock = remembered("2048", "AUTO_MERGE");
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    mock.answer_next_prompt(Some(&["go"]));
    send(&routes(), "shop").unwrap();
    assert_eq!(
        imports(&mock).pop().unwrap().url,
        "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN"
    );

    // Another workspace: nothing was chosen for it, so the questions start over — and its answer does
    // not move the first one.
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send_at("/home/dev/other", &routes(), "other").unwrap_err();
    assert_eq!(mock.storage()[&chosen(SCOPE)], "2048", "the first project keeps its own answer");
}

/// 匹配到相同接口时 and 匹配到相同数据模型时 are their own settings, answered apart and sent as the
/// API's own two keys. 接口位置改变时 is the third.
#[test]
fn an_import_mode_in_the_settings_is_the_one_sent() {
    let mock = configured(
        &[Some(PROJECT), Some(GO)],
        &[("overwrite", "\"OVERWRITE_EXISTING\""), ("schemaOverwrite", "\"KEEP_EXISTING\""), ("moved", "\"MOVE\"")],
    );
    replies_with(&mock, counters(0, 4, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    assert_eq!(body["options"]["endpointOverwriteBehavior"], "OVERWRITE_EXISTING");
    assert_eq!(body["options"]["schemaOverwriteBehavior"], "KEEP_EXISTING");
    assert_eq!(body["options"]["updateFolderOfChangedEndpoint"], json!(true), "接口位置改变时: 移动到对应目录");
}

/// Asked rather than set, the two new questions are remembered like the others, and a project whose
/// settings say nothing still gets the conservative answer for a moved endpoint.
#[test]
fn the_new_questions_are_asked_once_and_remembered() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.storage()[&schema(SCOPE)], "AUTO_MERGE");
    assert!(!mock.storage().contains_key(&moved(SCOPE)));
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    assert_eq!(
        body["options"]["updateFolderOfChangedEndpoint"],
        json!(false),
        "no setting and no answer means the endpoint keeps its directory"
    );
}

/// 接口位置改变时 answered rather than set: the pick, then what the request carries.
#[test]
fn being_asked_about_a_moved_endpoint_remembers_the_directory_choice() {
    let mock = configured(
        &[Some(PROJECT), Some(MERGE), Some(MERGE), Some(MOVED), Some(GO)],
        &[("overwrite", "\"ASK\""), ("schemaOverwrite", "\"ASK\""), ("moved", "\"ASK\"")],
    );
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.storage()[&moved(SCOPE)], "MOVE");
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    assert_eq!(body["options"]["updateFolderOfChangedEndpoint"], json!(true));
}

/// A route belonging to another module of the same workspace: what the table is for.
fn in_module(path: &str, method: &str, module: &str, class: &str) -> Route {
    let mut one = route(path, method);
    one.module = module.to_string();
    one.file = format!("{module}/src/main/java/com/shop/{class}Controller.java");
    one.class = format!("com.shop.{class}Controller");
    one.function = "list".to_string();
    one
}

/// The two options a batch is sent with that no other batch shares.
fn options(request: &HttpRequest) -> Value {
    let body: Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
    body["options"].clone()
}

/// The document one request carried.
fn carried(request: &HttpRequest) -> Value {
    let body: Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
    serde_json::from_str(body["input"].as_str().unwrap()).unwrap()
}

/// 功能一：each row of the module table sends its own document to its own project, folder, data
/// model folder and branch. Two modules never travel in one import.
#[test]
fn a_mapped_module_is_uploaded_where_its_row_says() {
    let rows = r#"[
      {"enabled":true,"module":"core","project":"1024","apifoxModule":"77","folder":"后端","schemaFolder":"501","branch":"9"},
      {"enabled":true,"module":"api","project":"2048","folder":"接口"}
    ]"#;
    let mock = configured(&ASKS, &[("modules", rows)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    let two = vec![route("/basic/operator/pageList", "POST"), in_module("/basic/order/list", "GET", "api", "Order")];
    let line = send(&two, "shop").unwrap();

    let sent = imports(&mock);
    assert_eq!(sent.len(), 2, "one import per target");
    assert_eq!(sent[0].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");
    assert_eq!(sent[1].url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    assert_eq!(options(&sent[0])["targetSchemaFolderId"], json!(501), "数据模型导入到");
    assert_eq!(options(&sent[0])["moduleId"], json!(77));
    assert_eq!(options(&sent[0])["targetBranchId"], json!(9));
    let second = options(&sent[1]);
    assert_eq!(second["moduleId"], Value::Null, "a cell the row leaves empty is not sent");
    assert_eq!(second["targetSchemaFolderId"], Value::Null);
    assert_eq!(second["deleteUnmatchedResources"], json!(false), "and never, for any batch");
    assert_eq!(
        carried(&sent[0])["paths"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["/basic/operator/pageList"]
    );
    assert_eq!(carried(&sent[1])["paths"].as_object().unwrap().keys().collect::<Vec<_>>(), ["/basic/order/list"]);
    assert_eq!(
        carried(&sent[0])["paths"]["/basic/operator/pageList"]["post"]["x-apifox-folder"],
        json!("后端/OperatorController"),
        "接口导入到 names the folder this row's controllers hang under"
    );
    assert_eq!(
        carried(&sent[1])["paths"]["/basic/order/list"]["get"]["x-apifox-folder"],
        json!("接口/OrderController")
    );
    // The summary says which part went where, and names the project it only knows by its id.
    assert!(line.contains("core → 「双本ERP」(1024)，目录「后端」：接口 新增 1、更新 0、跳过 0"), "said: {line}");
    assert!(line.contains("api → 2048，目录「接口」：接口 新增 1、更新 0、跳过 0"), "said: {line}");
}

/// A row speaks for the modules under it, so one line covers a whole subtree — and a row switched
/// off covers nothing, leaving the module to the settings above the table.
#[test]
fn a_row_covers_the_modules_below_it_and_a_disabled_row_covers_nothing() {
    let nested = r#"[{"enabled":true,"module":"common","project":"1024","folder":"公共"}]"#;
    let mock = configured(&ASKS, &[("modules", nested)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(
        &[
            in_module("/common/a", "GET", "common/common-all", "A"),
            in_module("/common/b", "GET", "common/common-core", "B"),
        ],
        "shop",
    )
    .unwrap();
    let sent = imports(&mock);
    assert_eq!(sent.len(), 1, "one row, one import");
    assert_eq!(carried(&sent[0])["paths"].as_object().unwrap().keys().collect::<Vec<_>>(), ["/common/a", "/common/b"]);
    assert_eq!(sent[0].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");

    let off = r#"[{"enabled":false,"module":"core","project":"2048"}]"#;
    let mock = configured(&ASKS, &[("modules", off)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(
        imports(&mock)[0].url,
        "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN",
        "the answer from the project question, not the row's"
    );
}

/// 功能二：a controller that says it belongs to a module the table has no row for is not a decision
/// the plugin makes on its own — the tag was written to send it somewhere else.
#[test]
fn a_module_the_table_does_not_name_offers_the_settings_page_and_stops() {
    let rows = r#"[{"enabled":true,"module":"core","project":"1024"}]"#;
    let named = || {
        let mut one = route("/mini/order/list", "GET");
        one.module = "员工小程序".to_string();
        one.file = "api/eairp-api/src/main/java/com/shop/MiniController.java".to_string();
        one
    };
    let mock = configured(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["settings"][..])], &[("modules", rows)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(
        send(&[named()], "shop").unwrap(),
        "已打开 Code2Api 设置页：为 「员工小程序」 补上对应关系，然后重新上传。"
    );
    assert!(imports(&mock).is_empty(), "nothing went out while the mapping was missing");
    assert_eq!(mock.opened_settings(), [Some("upload".to_string())], "and the page that holds the table opens");

    // Answered "upload it with the rest" is the old single-module behaviour, kept on purpose.
    let mock =
        configured(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["default"][..]), Some(GO)], &[("modules", rows)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&[named(), route("/basic/operator/pageList", "POST")], "shop").unwrap();
    let sent = imports(&mock);
    assert_eq!(sent.len(), 1, "both went in one document");
    assert_eq!(sent[0].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");
    assert_eq!(
        carried(&sent[0])["paths"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["/mini/order/list", "/basic/operator/pageList"]
    );
}

/// A module the source never named is not a missing mapping: without a row it follows the settings,
/// as it did before the table existed.
#[test]
fn a_code_module_with_no_row_and_no_module_tag_uses_the_default_target() {
    let rows = r#"[{"enabled":true,"module":"core","project":"1024"}]"#;
    let mock = configured(&ASKS, &[("modules", rows)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&[in_module("/other/list", "GET", "report", "Report")], "shop").unwrap();
    assert_eq!(imports(&mock).len(), 1, "and it was not stopped to ask about it");
}

/// The default the page starts on is the question, not an answer: a mode nobody chose must not
/// quietly rewrite what someone added in Apifox by hand.
/// Apifox counts only what it changed, so re-uploading a document that already matches the project
/// answers every counter 0. Nothing failed and nothing moved: say that instead of a list of zeroes.
#[test]
fn an_import_that_changed_nothing_says_so() {
    let mock = configured(
        &[Some(PROJECT), Some(GO)],
        &[("overwrite", "\"AUTO_MERGE\""), ("schemaOverwrite", "\"AUTO_MERGE\"")],
    );
    replies_with(&mock, counters(0, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "Apifox 里的接口和数据模型没有变化：已与本次上传一致");
}

/// The four lists a target is picked from, answered as Apifox answers them. The interface tree is
/// nested, since that is how the folder call returns it; the model tree has two roots, so a pick of
/// one of them cannot be confused with the other.
const ENDPOINTS: &str = r#"{"data":[{"id":6492412,"name":"根目录","children":[{"id":7001,"name":"后端","children":[{"id":7002,"name":"erp"}]}]}]}"#;
const MODELS: &str = r#"{"data":[{"id":2185441,"name":"宠物店"},{"id":2185442,"name":"后端","children":[{"id":2185443,"name":"公共"}]}]}"#;
const ONE_MODULE: &str = r#"{"data":[{"id":2806606,"name":"默认模块"}]}"#;
const MAIN_ONLY: &str = r#"{"data":[{"id":1572235,"name":"main"}]}"#;

/// Every fetch: each list where the picker reads it, `response` for the import itself.
fn listing(mock: &MockHost, response: HttpResponse) {
    let bodies = [
        ("/api/v1/user-projects", LIST),
        ("/api/v1/api-detail-folders", ENDPOINTS),
        ("/api-schema-folders", MODELS),
        ("/modules", ONE_MODULE),
        ("/sprint-branches", MAIN_ONLY),
    ];
    mock.on_fetch(move |request| {
        for (part, body) in bodies {
            if request.url.contains(part) {
                return Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() });
            }
        }
        Ok(response.clone())
    });
}

/// 功能一的核心：目录不是填出来的，是从 Apifox 的树里选的，选完送的是它的 id。
#[test]
fn the_folder_picked_out_of_apifox_is_the_folder_the_import_names() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["7001"]), Some(&["2185442"]), Some(GO)]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();

    let sent = imports(&mock).remove(0);
    let body = options(&sent);
    assert_eq!(body["targetEndpointFolderId"], json!(7001), "接口目录, by its id");
    assert_eq!(body["targetSchemaFolderId"], json!(2185442), "数据模型目录, by its id");
    assert_eq!(body.get("moduleId"), None, "a project with one 模块 is not asked about");
    assert_eq!(body.get("targetBranchId"), None, "and neither is its only branch");
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("OperatorController"),
        "the id places the batch, so the document only names the controller's own layer"
    );
    assert!(mock.storage()[&targets(SCOPE)].contains("\"endpoint\":7001"), "remembered for this module");

    // The second upload of the same module asks nothing and sends the same place.
    mock.answer_next_prompt(Some(&["go"]));
    let before = mock.requests().len();
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.requests().len() - before, 1, "no list is read again: {:?}", urls(&mock));
    let again = imports(&mock).pop().unwrap();
    assert_eq!(options(&again)["targetEndpointFolderId"], json!(7001), "the same place, without asking");
}

/// A row of the settings table may say a directory in words: the id is looked up in Apifox's tree, so
/// the page does not ask anyone to hunt for numbers.
#[test]
fn a_row_that_names_a_folder_sends_the_id_that_folder_has() {
    let rows = r#"[{"enabled":true,"module":"core","folder":"后端/erp","schemaFolder":"公共","branch":"main"}]"#;
    let mock = configured(&ASKS, &[("modules", rows)]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    let body = options(&sent);
    assert_eq!(body["targetEndpointFolderId"], json!(7002), "根目录/后端/erp");
    assert_eq!(body["targetSchemaFolderId"], json!(2185443), "后端/公共");
    assert_eq!(body["targetBranchId"], json!(1572235));
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("OperatorController"),
        "the row's name became an id, so the document keeps only the controller"
    );
}

/// A directory the tree does not have yet is still a place the user can send a module's interfaces:
/// the name goes into the document, and the folder it belongs under keeps its id.
#[test]
fn a_new_directory_is_written_into_the_document_under_the_parent_picked() {
    let mock = answered(&[
        Some(PROJECT),
        Some(MERGE),
        Some(MERGE),
        Some(&["new"]),
        Some(&["客户小程序"]),
        Some(&["6492412"]),
        Some(&["2185441"]),
        Some(GO),
    ]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent)["targetEndpointFolderId"], json!(6492412), "the parent it is built under");
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("客户小程序/OperatorController"),
        "one layer for the new directory, one for the controller"
    );
}

/// A list Apifox will not answer is not a reason to stop: nothing is asked, no folder is named, and
/// the run goes on to the project's root, where the first uploads of a project belong.
#[test]
fn a_target_list_that_cannot_be_read_asks_nothing_and_names_no_folder() {
    let mock = answered(&ASKS);
    let bodies =
        [("/api-detail-folders", 500), ("/api-schema-folders", 500), ("/modules", 500), ("/sprint-branches", 500)];
    mock.on_fetch(move |request| {
        for (part, status) in bodies {
            if request.url.contains(part) {
                return Ok(HttpResponse { status, headers: vec![], body: b"{\"errorMessage\":\"no\"}".to_vec() });
            }
        }
        if request.url.ends_with("/api/v1/user-projects") {
            return Ok(projects_response());
        }
        Ok(counters(1, 0, 0, 0, json!([])))
    });
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    let sent = imports(&mock).pop().unwrap();
    let body = options(&sent);
    assert_eq!(body.get("targetEndpointFolderId"), None, "nothing was picked, so nothing is claimed");
    assert_eq!(body.get("targetSchemaFolderId"), None);
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("OperatorController"),
        "and the document files them by controller, from the project's root"
    );
}

/// What Apifox says about the directories an import made is what tells a person the interfaces landed
/// where they picked: a run that made none says so too.
#[test]
fn the_directories_an_import_makes_are_counted_with_the_rest() {
    let mock = answered(&ASKS);
    replies_with(&mock, HttpResponse {
        status: 200,
        headers: vec![],
        body: br#"{"data":{"counters":{"endpointCreated":3,"endpointUpdated":0,"endpointIgnored":0,"endpointFailed":0,"schemaCreated":1,"schemaUpdated":0,"schemaIgnored":0,"schemaFailed":0,"endpointFolderCreated":2,"endpointFolderUpdated":0,"endpointFolderFailed":0,"endpointFolderIgnored":0,"schemaFolderCreated":0,"schemaFolderUpdated":0,"schemaFolderFailed":0,"schemaFolderIgnored":0}}}"#.to_vec(),
    });
    assert_eq!(
        send(&routes(), "shop").unwrap(),
        "接口 新增 3、更新 0、跳过 0；数据模型 新增 1、更新 0、跳过 0；新建接口目录 2 个"
    );
}

/// [`listing`] with a model tree of its own: whether the 数据模型目录 question is worth asking
/// depends on how many folders that tree has, and the shipped one always has two.
fn with_model_tree(mock: &MockHost, models: &str, response: HttpResponse) {
    let owned = models.to_string();
    let bodies = [
        ("/api/v1/user-projects", LIST.to_string()),
        ("/api/v1/api-detail-folders", ENDPOINTS.to_string()),
        ("/api-schema-folders", owned),
        ("/modules", ONE_MODULE.to_string()),
        ("/sprint-branches", MAIN_ONLY.to_string()),
    ];
    mock.on_fetch(move |request| {
        for (part, body) in &bodies {
            if request.url.contains(part) {
                return Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() });
            }
        }
        Ok(response.clone())
    });
}

/// 数据模型目录 is asked even where there is only one to pick: a project's models have nowhere agreed
/// to be filed until someone says so, and taking the only row would file them silently. Answered with
/// the root, the import names no folder and the document stamps none.
#[test]
fn the_only_model_folder_is_still_a_question_and_the_root_is_its_default() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["7001"]), Some(&["root"]), Some(GO)]);
    with_model_tree(&mock, r#"{"data":[{"id":2185441,"name":"宠物店"}]}"#, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent).get("targetSchemaFolderId"), None, "the root is the absence of a folder");
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!(""), "and the models are filed under nothing");
    assert!(
        mock.storage()[&targets(SCOPE)].contains("\"schema\":null,\"modelsFolder\":\"\""),
        "remembered as the root, so the next upload of this module asks nothing: {:?}",
        mock.storage()[&targets(SCOPE)]
    );
}

#[test]
fn the_model_folder_answered_from_the_list_is_the_folder_the_import_names() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["7001"]), Some(&["2185441"]), Some(GO)]);
    with_model_tree(&mock, r#"{"data":[{"id":2185441,"name":"宠物店"}]}"#, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent)["targetSchemaFolderId"], json!(2185441));
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!(""), "an existing folder needs no path beside it");
}

/// A new model directory is expressible: the parent goes to the import as an id, the new layer goes
/// into the document as the folder every model names.
#[test]
fn a_new_model_directory_is_built_under_the_parent_picked() {
    let mock = answered(&[
        Some(PROJECT),
        Some(MERGE),
        Some(MERGE),
        Some(&["7001"]),
        Some(&["new"]),
        Some(&["控制器模型"]),
        Some(&["2185442"]),
        Some(GO),
    ]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent)["targetSchemaFolderId"], json!(2185442), "建在「后端」下");
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!("控制器模型"), "the new layer only");
}

/// A settings row may pin the models' folder instead of being asked: a name the tree has is an id,
/// one it does not is a directory this upload builds under the models' root.
#[test]
fn a_row_naming_a_model_folder_the_tree_lacks_builds_it_without_asking() {
    let rows = r#"[{"enabled":true,"module":"core","folder":"后端/erp","schemaFolder":"新模型"}]"#;
    let mock = configured(&ASKS, &[("modules", rows)]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent)["targetEndpointFolderId"], json!(7002), "the interface cell resolved to its id");
    assert_eq!(options(&sent).get("targetSchemaFolderId"), None, "the model cell named nothing that exists");
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!("新模型"));
}

/// A model folder under a path the tree does have is still an id, so the document names no layer.
#[test]
fn a_row_naming_a_model_folder_by_its_path_sends_that_id() {
    let rows = r#"[{"enabled":true,"module":"core","folder":"后端/erp","schemaFolder":"后端/公共"}]"#;
    let mock = configured(&ASKS, &[("modules", rows)]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent)["targetSchemaFolderId"], json!(2185443));
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!(""));
}

/// Both kinds of directory can come out of one import, and the counts are said apart: a person
/// reading 「新建目录 2 个」 cannot tell which tree grew.
#[test]
fn a_run_that_makes_both_kinds_of_directory_names_them_apart() {
    let mock = answered(&ASKS);
    replies_with(&mock, HttpResponse {
        status: 200,
        headers: vec![],
        body: br#"{"data":{"counters":{"endpointCreated":3,"endpointUpdated":0,"endpointIgnored":0,"endpointFailed":0,"schemaCreated":1,"schemaUpdated":0,"schemaIgnored":0,"schemaFailed":0,"endpointFolderCreated":2,"endpointFolderUpdated":0,"endpointFolderFailed":0,"endpointFolderIgnored":0,"schemaFolderCreated":1,"schemaFolderUpdated":0,"schemaFolderFailed":0,"schemaFolderIgnored":0}}}"#.to_vec(),
    });
    assert_eq!(
        send(&routes(), "shop").unwrap(),
        "接口 新增 3、更新 0、跳过 0；数据模型 新增 1、更新 0、跳过 0；新建接口目录 2 个、数据模型目录 1 个"
    );
}

#[test]
fn being_asked_every_time_leaves_the_question_in_place() {
    let mock = configured(&ASKS, &[("overwrite", "\"ASK\"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.storage()[&mode(SCOPE)], "AUTO_MERGE", "and the answer is remembered as before");
}

#[test]
fn a_folder_in_the_settings_files_every_controller_under_it() {
    let mock = configured(&ASKS, &[("folder", "\" 后端/eairp/ \"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert_eq!(doc["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"], "后端/eairp/OperatorController");
}

#[test]
fn a_private_server_is_where_the_upload_goes() {
    let private = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = granted(&ASKS, &[("server", "\"private\""), ("baseUrl", "\"https://apifox.corp.example/\"")], private);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(
        imports(&mock).remove(0).url,
        "https://apifox.corp.example/v1/projects/1024/import-openapi?locale=zh-CN"
    );
    // The list is read from the private deployment too, since that is where the projects are.
    assert_eq!(mock.requests()[0].url, "https://apifox.corp.example/api/v1/user-projects");
}

/// The token rides on this request, so an address that is not an https server stops the upload:
/// quietly using the public site instead would file the project somewhere the user did not choose.
#[test]
fn an_address_that_is_not_a_server_stops_the_upload_and_names_the_field() {
    for url in ["http://apifox.corp.example", "apifox.internal", "https://", "https://a b", ""] {
        let mock = configured(&[], &[("server", "\"private\""), ("baseUrl", &format!("\"{url}\""))]);
        replies_with(&mock, counters(1, 0, 0, 0, json!([])));
        let error = format!("{}", send(&routes(), "shop").unwrap_err());
        assert!(error.contains("「私有化部署」的服务器地址"), "for {url:?}: {error}");
        assert_eq!(mock.fetches(), 0, "for {url:?}");
        assert_eq!(mock.opened_settings(), [Some("upload".to_string())], "for {url:?}");
    }
}

/// A list Apifox cannot answer (private deployment mid-upgrade, no projects, a network hiccup) leaves
/// the id to type, as before — but a refused permission stops instead of asking for something that
/// could not be sent anyway.
#[test]
fn a_list_that_cannot_be_read_leaves_the_id_to_type() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(GO)]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    assert_eq!(imports(&mock)[0].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");

    let mock = answered(&[Some(&["eairp"][..])]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("不是项目 ID"), "said: {error}");
    assert!(mock.requests().iter().any(|r| r.url.ends_with("/api/v1/user-projects")), "the list was tried");
    assert!(imports(&mock).is_empty(), "nothing was uploaded");
}

#[test]
fn a_refused_permission_is_stopped_at_instead_of_being_asked_around() {
    let mock = MockHost::install().with_capabilities(&["project.read", "storage", "secrets"]);
    mock.set_secret("apifox_token", TOKEN);
    for answer in &ASKS {
        mock.answer_next_prompt(*answer);
    }
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("api.apifox.com"), "said: {error}");
    assert!(error.contains("权限"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1, "and once: the page is where this is fixed");
    assert_eq!(mock.fetches(), 0);
    assert_eq!(mock.storage().len(), 0, "no half-asked answer was remembered");
}

#[test]
fn dismissing_a_question_sends_nothing_and_is_not_reported_as_a_failure() {
    for dismissed in 0..ASKS.len() {
        let mut answers = ASKS;
        answers[dismissed] = None;
        let mock = answered(&answers);
        replies_with(&mock, counters(1, 0, 0, 0, json!([])));
        assert_eq!(send(&routes(), "shop").unwrap(), "已取消上传。", "question {dismissed} dismissed");
        assert!(imports(&mock).is_empty(), "a dismissed question uploads nothing");
    }
}

#[test]
fn a_project_id_that_is_not_a_number_is_refused_before_anything_is_sent() {
    let mock = answered(&[Some(&["eairp"][..])]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    let error = send(&routes(), "shop").unwrap_err();
    assert!(matches!(error, Error::Invalid(_)), "got {error:?}");
    assert!(format!("{error}").contains("不是项目 ID"), "said: {error}");
    assert_eq!(imports(&mock).len(), 0);
}

/// The answers left behind by a run where the user answered every question, for `scope`.
fn remembered_for(scope: &str, project: &str, decision: &str) -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    host::storage::set(&chosen(scope), project).unwrap();
    host::storage::set(&mode(scope), decision).unwrap();
    host::storage::set(&schema(scope), decision).unwrap();
    mock.answer_next_prompt(Some(&["go"]));
    mock
}

/// What the first project's answers look like, for the tests that are not about the asking.
fn remembered(project: &str, decision: &str) -> MockHost {
    remembered_for(SCOPE, project, decision)
}

#[test]
fn a_project_apifox_refuses_is_not_remembered_for_the_next_upload() {
    let mock = remembered("1024", "OVERWRITE_EXISTING");
    replies_with(
        &mock,
        HttpResponse {
            status: 403,
            headers: vec![],
            body: r#"{"errorMessage":"No project maintainer privilege"}"#.as_bytes().to_vec(),
        },
    );
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("No project maintainer privilege"), "said: {error}");
    assert!(error.contains("项目 ID 已清除"), "said: {error}");
    assert_eq!(host::storage::get(&chosen(SCOPE)).unwrap(), None, "the refused project is not used again");
    assert!(host::storage::get(&mode(SCOPE)).unwrap().is_some(), "the import mode was not the problem");
}

#[test]
fn a_refused_token_keeps_the_project_remembered() {
    let mock = remembered("1024", "AUTO_MERGE");
    replies_with(&mock, HttpResponse { status: 401, headers: vec![], body: "Unauthorized Error".as_bytes().to_vec() });
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("401"), "said: {error}");
    assert_eq!(
        host::storage::get(&chosen(SCOPE)).unwrap().as_deref(),
        Some("1024"),
        "a 401 is about the token, not the project"
    );
}

#[test]
fn forgetting_answers_brings_the_first_question_back() {
    let _mock = remembered("1024", "AUTO_MERGE");
    assert_eq!(
        forget_answers(SCOPE),
        "已清除本项目记住的项目 ID、接口导入方式、数据模型导入方式，下次上传会重新问。其它工程的答案不变。"
    );
    assert!(host::storage::keys("").unwrap().is_empty(), "all of them, and nothing else the plugin kept");
    // The project question is asked again, and it is a pick this time: the answer meant for the
    // go-ahead is not one of its rows, so it cannot land anywhere but the project.
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    mock.answer_next_prompt(Some(&["2048"]));
    mock.answer_next_prompt(Some(&["AUTO_MERGE"]));
    mock.answer_next_prompt(Some(&["KEEP_EXISTING"]));
    mock.answer_next_prompt(Some(&["go"]));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    assert_eq!(imports(&mock)[0].url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    assert_eq!(body["options"]["schemaOverwriteBehavior"], "KEEP_EXISTING", "asked again, answered differently");
    assert_eq!(
        forget_answers(SCOPE),
        "已清除本项目记住的项目 ID、接口导入方式、数据模型导入方式、每个模块的上传位置，下次上传会重新问。其它工程的答案不变。"
    );
    assert_eq!(forget_answers(SCOPE), "这个项目没有记住过 Apifox 项目 ID 和导入方式，下次上传会照常问。");
}

#[test]
fn a_path_that_was_never_answered_is_left_out_and_said_so() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    let mut some = routes();
    some.push(route("${module.base}/silent", "POST"));
    let line = send(&some, "shop").unwrap();
    assert_eq!(line, "接口 新增 1、更新 0、跳过 0；1 个路径含未解析的占位符，未上传");
    let sent = imports(&mock).remove(0);
    let body: Value = serde_json::from_slice(&sent.body.unwrap()).unwrap();
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert!(doc["paths"].get("/basic/operator/list").is_some());
    assert!(doc["paths"].get("${module.base}/silent").is_none());
}

#[test]
fn a_partial_import_never_reads_as_a_success() {
    let mock = answered(&ASKS);
    let errors = json!([
        { "message": "接口路径冲突", "code": 422 },
        { "message": "字段类型无法识别", "code": 422 },
    ]);
    replies_with(&mock, counters(1, 0, 0, 2, errors));
    let error = send(&routes(), "shop").unwrap_err();
    let said = format!("{error}");
    assert!(said.contains("部分接口没有导入成功"), "said: {said}");
    assert!(said.contains("2 个接口失败"), "said: {said}");
    assert!(said.contains("接口路径冲突（422）"), "said: {said}");
    assert!(said.contains("还有 1 条"), "said: {said}");
}

#[test]
fn an_answer_that_is_not_an_import_result_is_not_read_as_one() {
    let mock = answered(&ASKS);
    replies_with(&mock, HttpResponse { status: 401, headers: vec![], body: b"unauthorized".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("Apifox 返回 401"));

    let mock = answered(&ASKS);
    replies_with(&mock, HttpResponse { status: 200, headers: vec![], body: b"<html>login</html>".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("不是 JSON"));

    let mock = answered(&ASKS);
    replies_with(&mock, HttpResponse { status: 200, headers: vec![], body: b"{\"data\":{}}".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("没有给出导入结果"));
}

#[test]
fn an_expired_api_version_says_what_has_to_change() {
    let mock = answered(&ASKS);
    let body = r#"{"success":false,"errorCode":"403001","errorMessage":"开放 API 版本号已失效，请使用最新的开放 API 版本号！"}"#;
    replies_with(&mock, HttpResponse { status: 403, headers: vec![], body: body.as_bytes().to_vec() });
    let said = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(said.contains("开放 API 版本号已失效"), "said: {said}");
    assert!(said.contains("插件需要跟上"), "said: {said}");
}

#[test]
fn a_request_that_fails_is_not_read_as_an_import() {
    let mock = answered(&ASKS);
    mock.on_fetch(|_| Err(Error::Cancelled));
    // The mock rewrites a handler error into one failure once a secret has been filled, so this
    // proves the plugin does not turn a failed request into counters. What the user reads when they
    // press cancel is verified in the running app.
    assert!(send(&routes(), "shop").is_err());
}

#[test]
fn the_token_appears_in_the_one_header_it_belongs_to() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).remove(0);
    assert_eq!(sent.url.matches(TOKEN).count(), 0, "the token is not in the URL");
    assert_eq!(
        String::from_utf8_lossy(sent.body.as_deref().unwrap_or_default()).matches(TOKEN).count(),
        0,
        "nor in the document"
    );
    assert_eq!(
        sent.headers.iter().filter(|(_, value)| value.contains(TOKEN)).count(),
        1,
        "and in exactly one header: {:?}",
        sent.headers
    );
    assert_eq!(mock.storage().values().filter(|value| value.contains(TOKEN)).count(), 0, "and never remembered");
}

#[test]
fn a_refused_permission_opens_the_page_where_it_is_granted() {
    let mock = MockHost::install().with_capabilities(&["project.read", "storage", "secrets"]);
    mock.set_secret("apifox_token", TOKEN);
    for answer in &ASKS {
        mock.answer_next_prompt(*answer);
    }
    let error = send(&routes(), "shop").unwrap_err();
    assert!(format!("{error}").contains("api.apifox.com"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1, "the user is shown where to allow it");
    assert_eq!(mock.requests().len(), 0);
}

#[test]
fn without_a_token_the_upload_says_where_to_put_it() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    let error = send(&routes(), "shop").unwrap_err();
    assert!(format!("{error}").contains("apifox_token"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1, "the page it names is the one that opens");
    assert_eq!(mock.fetches(), 0);
    assert_eq!(mock.requests().len(), 0);
}

/// A token stored while the `secrets` capability is refused reads as no token at all, which is why
/// the answer names the switch next to the field rather than the field alone.
#[test]
fn a_token_the_plugin_may_not_read_is_answered_like_a_missing_one() {
    let mock = MockHost::install().with_capabilities(&["project.read", "storage", "net:api.apifox.com"]);
    mock.set_secret("apifox_token", TOKEN);
    let error = send(&routes(), "shop").unwrap_err();
    assert!(format!("{error}").contains("钥匙串"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1);
    assert_eq!(mock.requests().len(), 0, "and no request went out with a header the host would not fill");
}

#[test]
fn an_empty_scope_is_answered_without_asking_anything() {
    let mock = answered(&[]);
    assert_eq!(send(&[], "shop").unwrap(), "这个范围内没有扫描到接口。");
    assert_eq!(mock.fetches(), 0);
    assert!(mock.tasks().is_empty(), "nothing to report progress on");
}

#[test]
fn the_token_check_reads_the_account_and_leaves_the_token_where_it_belongs() {
    let mock = answered(&[]);
    let body = r#"{"data":{"id":7,"name":"狐哥"}}"#;
    mock.on_fetch(move |_| Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() }));
    assert_eq!(
        check(SCOPE).unwrap(),
        "令牌有效：狐哥。本项目还没有选择 Apifox 项目：用「code2api: 选择上传到哪个 Apifox 项目」，或上传时选。"
    );
    let sent = mock.requests().remove(0);
    assert_eq!(sent.method, "GET");
    assert_eq!(sent.url, "https://api.apifox.com/api/v1/current-user");
    let header = |name: &str| sent.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    assert_eq!(header("Authorization").as_deref(), Some("Bearer tok-1234567890"));
    assert_eq!(header("X-Apifox-Api-Version").as_deref(), Some("2024-03-28"));
    assert_eq!(sent.url.matches(TOKEN).count(), 0, "the token is not in the URL");
}

/// An account the API answers without a name is still a valid token; the check does not need one.
#[test]
fn a_token_check_without_a_name_still_says_the_token_works() {
    let mock = answered(&[]);
    mock.on_fetch(|_| Ok(HttpResponse { status: 200, headers: vec![], body: br#"{"data":{"id":7}}"#.to_vec() }));
    assert!(check(SCOPE).unwrap().starts_with("令牌有效：Apifox 认这个令牌。"));
}

/// The project a workspace chose is checked too, since that is the refusal an upload would hit and the
/// one nobody thinks to look for before pressing the button. The page cannot show the answer, so this
/// button is also where it is readable.
#[test]
fn the_token_check_reads_the_project_this_workspace_chose() {
    let mock = remembered("2048", "AUTO_MERGE");
    mock.on_fetch(|request| {
        let scoped = request.url.ends_with("/api/v1/projects/2048/settings");
        let body = if scoped {
            r#"{"errorMessage":"No project maintainer privilege"}"#
        } else {
            r#"{"data":[{"id":7,"name":"狐哥"}]}"#
        };
        Ok(HttpResponse { status: if scoped { 403 } else { 200 }, headers: vec![], body: body.as_bytes().to_vec() })
    });
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("No project maintainer privilege"), "said: {error}");
    let requests = mock.requests();
    assert_eq!(requests.len(), 2, "the account was readable, the project was not");
    let header = |name: &str| requests[1].headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    assert_eq!(header("X-Project-Id").as_deref(), Some("2048"), "and it names the project it asks about");
}

#[test]
fn a_check_says_the_chosen_project_by_name_when_apifox_lists_it() {
    let mock = remembered("2048", "AUTO_MERGE");
    mock.on_fetch(|request| {
        let body = if request.url.ends_with("/api/v1/user-projects") {
            LIST
        } else if request.url.ends_with("/api/v1/projects/2048/settings") {
            r#"{"data":{"id":2048}}"#
        } else {
            r#"{"data":{"id":7,"name":"狐哥"}}"#
        };
        Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() })
    });
    assert_eq!(check(SCOPE).unwrap(), "令牌有效：狐哥。本项目上传到「演示项目」(2048)，可以访问。");
}

#[test]
fn a_refused_token_is_said_as_apifox_said_it() {
    let mock = answered(&[]);
    replies_with(&mock, HttpResponse { status: 401, headers: vec![], body: b"Unauthorized Error".to_vec() });
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("Apifox 返回 401"), "said: {error}");
    assert!(error.contains("Unauthorized"), "said: {error}");
}

#[test]
fn a_refusal_that_lists_the_fields_it_rejected_says_both() {
    let mock = answered(&[]);
    let body =
        r#"{"message":"Invalid Parameter","data":{"details":[{"field":"input","message":"OpenAPI 数据不能为空"}]}}"#;
    replies_with(&mock, HttpResponse { status: 422, headers: vec![], body: body.as_bytes().to_vec() });
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("Invalid Parameter"), "said: {error}");
    assert!(error.contains("OpenAPI 数据不能为空"), "said: {error}");
}

#[test]
fn checking_without_a_token_opens_the_page_holding_the_field() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    assert!(format!("{}", check(SCOPE).unwrap_err()).contains("apifox_token"));
    assert_eq!(mock.opened_permissions(), 1);
    assert_eq!(mock.fetches(), 0, "and no request went out without it");
}

/// The tree Apifox answers `/api/v1/api-detail-folders` with, walked into what a picker lists: a
/// path per folder, with the root kept, because a project has one root per 模块.
#[test]
fn a_folder_tree_reads_as_paths_and_ids() {
    let value: Value = serde_json::from_str(
        r#"{"data":[
            {"id":6492412,"name":"根目录","projectId":1380533,"moduleId":2806606,"parentId":0,"children":[
                {"id":7001,"name":"后端","parentId":6492412,"children":[{"id":"7002","name":"erp","parentId":7001,"children":[]}]},
                {"id":7003,"name":"客户小程序","parentId":6492412}]},
            {"id":6492413,"name":"根目录","moduleId":2999999,"parentId":0,"children":[
                {"id":7004,"name":"后端","parentId":6492413}]}]}"#,
    )
    .unwrap();
    let rows = flat(&value).into_iter().map(|f| format!("{}#{}", f.path, f.id)).collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            "根目录#6492412",
            "根目录/后端#7001",
            "根目录/后端/erp#7002",
            "根目录/客户小程序#7003",
            "根目录#6492413",
            "根目录/后端#7004"
        ],
        "two roots of the same name still read apart"
    );
}

#[test]
fn a_module_or_branch_list_keeps_the_names_worth_reading() {
    let value: Value = serde_json::from_str(
        r#"{"data":[{"id":"2806606","name":" 默认模块 ","key":"default"},{"id":1572235,"name":"main","isMain":true},{"name":"没有 id"}]}"#,
    )
    .unwrap();
    let rows = named(&value).into_iter().map(|n| format!("{}#{}", n.name, n.id)).collect::<Vec<_>>();
    assert_eq!(rows, ["默认模块#2806606", "main#1572235"], "a row without an id is not pickable");
    assert_eq!(named(&json!({"message": "no data"})).len(), 0, "an unexpected answer is an empty list");
}
