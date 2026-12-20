//! The upload as the user meets it: what the settings page says, the questions that are left, the
//! one request sent, and what the answer is worth. The token is only ever where the host puts it —
//! the plugin builds the header with the literal placeholder and never reads the secret.

use code2api::apifox::{check, choose_project, forget_answers, upload};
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
    upload(scope, routes, title, &mut |list, under| {
        let (doc, skipped) = document(list, title, under);
        Built { doc, skipped, notes: Vec::new() }
    })
}

fn route(path: &str, method: &str) -> Route {
    Route {
        framework: "Spring",
        file: "core/src/main/java/com/shop/OperatorController.java".to_string(),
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
const THREE: [Option<&[&str]>; 3] = [Some(PROJECT), Some(MERGE), Some(GO)];

/// Where a remembered answer for `scope` is kept, as `apifox` names it.
fn chosen(scope: &str) -> String {
    format!("project@{}", scope.trim_start_matches('/'))
}

fn mode(scope: &str) -> String {
    format!("overwrite@{}", scope.trim_start_matches('/'))
}

/// The name that goes with a remembered project id, so a question can say which project it means.
fn remembered_name(scope: &str) -> String {
    format!("project-name@{}", scope.trim_start_matches('/'))
}

#[test]
fn the_first_upload_asks_three_questions_and_sends_one_document() {
    let mock = answered(&THREE);
    replies_with(&mock, counters(3, 1, 2, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "新增 3 个、更新 1 个、跳过 2 个接口");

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
    let task = &mock.tasks()[0];
    assert_eq!(task.title, "上传接口到 Apifox");
    assert_eq!(task.reports.last().unwrap().0, 4, "the progress reaches its end: {:?}", task.reports);
}

#[test]
fn remembered_answers_are_not_asked_again() {
    let mock = answered(&THREE);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    // Only the go-ahead is scripted now: asking anything else would read a dismissed answer and
    // stop, and the upload would not have happened.
    mock.answer_next_prompt(Some(&["go"]));
    assert_eq!(send(&routes(), "shop").unwrap(), "新增 1 个、更新 0 个、跳过 0 个接口");
    // The first upload read the list to ask its question; the second had nothing to ask.
    assert_eq!(mock.requests().len(), 3);
    let sent = imports(&mock);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].url, "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN");
}

/// The project an upload goes to is not a setting: the page has one scope for every project, so an id
/// written there would file a different workspace's interfaces in it. It is read from Apifox instead.
#[test]
fn the_apifox_project_is_chosen_from_the_list_apifox_returns() {
    let mock = answered(&[Some(&["2048"]), Some(MERGE), Some(GO)]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "新增 1 个、更新 0 个、跳过 0 个接口");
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
        imports(&mock).last().unwrap().url,
        "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN"
    );

    // Another workspace: nothing was chosen for it, so the questions start over — and its answer does
    // not move the first one.
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send_at("/home/dev/other", &routes(), "other").unwrap_err();
    assert_eq!(mock.storage()[&chosen(SCOPE)], "2048", "the first project keeps its own answer");
}

#[test]
fn an_import_mode_in_the_settings_is_the_one_sent() {
    let mock = configured(&[Some(PROJECT), Some(GO)], &[("overwrite", "\"OVERWRITE_EXISTING\"")]);
    replies_with(&mock, counters(0, 4, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    assert_eq!(body["options"]["endpointOverwriteBehavior"], "OVERWRITE_EXISTING");
    assert_eq!(body["options"]["schemaOverwriteBehavior"], "OVERWRITE_EXISTING");
}

/// The default the page starts on is the question, not an answer: a mode nobody chose must not
/// quietly rewrite what someone added in Apifox by hand.
/// Apifox counts only what it changed, so re-uploading a document that already matches the project
/// answers every counter 0. Nothing failed and nothing moved: say that instead of a list of zeroes.
#[test]
fn an_import_that_changed_nothing_says_so() {
    let mock = configured(&[Some(PROJECT), Some(GO)], &[("overwrite", "\"AUTO_MERGE\"")]);
    replies_with(&mock, counters(0, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "Apifox 里的接口没有变化：已与本次上传一致");
}

#[test]
fn being_asked_every_time_leaves_the_question_in_place() {
    let mock = configured(&THREE, &[("overwrite", "\"ASK\"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.storage()[&mode(SCOPE)], "AUTO_MERGE", "and the answer is remembered as before");
}

#[test]
fn a_folder_in_the_settings_files_every_controller_under_it() {
    let mock = configured(&THREE, &[("folder", "\" 后端/eairp/ \"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert_eq!(doc["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"], "后端/eairp/OperatorController");
}

#[test]
fn a_private_server_is_where_the_upload_goes() {
    let private = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = granted(&THREE, &[("server", "\"private\""), ("baseUrl", "\"https://apifox.corp.example/\"")], private);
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
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(GO)]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "新增 1 个、更新 0 个、跳过 0 个接口");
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
    for answer in &THREE {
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
    for dismissed in 0..THREE.len() {
        let mut answers = THREE;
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

/// The answers left behind by a run where the user answered all three questions, for `scope`.
fn remembered_for(scope: &str, project: &str, decision: &str) -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    host::storage::set(&chosen(scope), project).unwrap();
    host::storage::set(&mode(scope), decision).unwrap();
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
    assert_eq!(forget_answers(SCOPE), "已清除本项目记住的项目 ID、导入方式，下次上传会重新问。其它工程的答案不变。");
    assert!(host::storage::keys("").unwrap().is_empty(), "both of them, and nothing else the plugin kept");
    // The project question is asked again, and it is a pick this time: the answer meant for the
    // go-ahead is not one of its rows, so it cannot land anywhere but the project.
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_secret("apifox_token", TOKEN);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    mock.answer_next_prompt(Some(&["2048"]));
    mock.answer_next_prompt(Some(&["AUTO_MERGE"]));
    mock.answer_next_prompt(Some(&["go"]));
    assert_eq!(send(&routes(), "shop").unwrap(), "新增 1 个、更新 0 个、跳过 0 个接口");
    assert_eq!(imports(&mock)[0].url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    assert_eq!(forget_answers(SCOPE), "已清除本项目记住的项目 ID、导入方式，下次上传会重新问。其它工程的答案不变。");
    assert_eq!(forget_answers(SCOPE), "这个项目没有记住过 Apifox 项目 ID 和导入方式，下次上传会照常问。");
}

#[test]
fn a_path_that_was_never_answered_is_left_out_and_said_so() {
    let mock = answered(&THREE);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    let mut some = routes();
    some.push(route("${module.base}/silent", "POST"));
    let line = send(&some, "shop").unwrap();
    assert_eq!(line, "新增 1 个、更新 0 个、跳过 0 个接口；1 个路径含未解析的占位符，未上传");
    let sent = imports(&mock).remove(0);
    let body: Value = serde_json::from_slice(&sent.body.unwrap()).unwrap();
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert!(doc["paths"].get("/basic/operator/list").is_some());
    assert!(doc["paths"].get("${module.base}/silent").is_none());
}

#[test]
fn a_partial_import_never_reads_as_a_success() {
    let mock = answered(&THREE);
    let errors = json!([
        { "message": "接口路径冲突", "code": 422 },
        { "message": "字段类型无法识别", "code": 422 },
    ]);
    replies_with(&mock, counters(1, 0, 0, 2, errors));
    let error = send(&routes(), "shop").unwrap_err();
    let said = format!("{error}");
    assert!(said.contains("部分接口没有导入成功"), "said: {said}");
    assert!(said.contains("2 个失败"), "said: {said}");
    assert!(said.contains("接口路径冲突（422）"), "said: {said}");
    assert!(said.contains("还有 1 条"), "said: {said}");
}

#[test]
fn an_answer_that_is_not_an_import_result_is_not_read_as_one() {
    let mock = answered(&THREE);
    replies_with(&mock, HttpResponse { status: 401, headers: vec![], body: b"unauthorized".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("Apifox 返回 401"));

    let mock = answered(&THREE);
    replies_with(&mock, HttpResponse { status: 200, headers: vec![], body: b"<html>login</html>".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("不是 JSON"));

    let mock = answered(&THREE);
    replies_with(&mock, HttpResponse { status: 200, headers: vec![], body: b"{\"data\":{}}".to_vec() });
    assert!(format!("{}", send(&routes(), "shop").unwrap_err()).contains("没有给出导入结果"));
}

#[test]
fn an_expired_api_version_says_what_has_to_change() {
    let mock = answered(&THREE);
    let body = r#"{"success":false,"errorCode":"403001","errorMessage":"开放 API 版本号已失效，请使用最新的开放 API 版本号！"}"#;
    replies_with(&mock, HttpResponse { status: 403, headers: vec![], body: body.as_bytes().to_vec() });
    let said = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(said.contains("开放 API 版本号已失效"), "said: {said}");
    assert!(said.contains("插件需要跟上"), "said: {said}");
}

#[test]
fn a_request_that_fails_is_not_read_as_an_import() {
    let mock = answered(&THREE);
    mock.on_fetch(|_| Err(Error::Cancelled));
    // The mock rewrites a handler error into one failure once a secret has been filled, so this
    // proves the plugin does not turn a failed request into counters. What the user reads when they
    // press cancel is verified in the running app.
    assert!(send(&routes(), "shop").is_err());
}

#[test]
fn the_token_appears_in_the_one_header_it_belongs_to() {
    let mock = answered(&THREE);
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
    for answer in &THREE {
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
