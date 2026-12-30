//! The upload as the user meets it: what the settings page says, the project's own answer file, the
//! questions that are left, the one request sent, and what the answer is worth. The token is only ever
//! where the host puts it — the plugin builds the header with the literal placeholder and never reads
//! the secret.

use code2api::apifox::{
    Outcome, check, choose_project, edit_row, flat, forget_answers, named, open_mapping, save_token,
    server_secret_name, upload,
};
use code2api::mapping::{Cell, Mapping, PATH};
use code2api::openapi::{Built, document};
use code2api::route::Route;
use openidea_plugin::{Error, HttpRequest, HttpResponse, host, mock::MockHost};
use serde_json::{Value, json};

const TOKEN: &str = "tok-1234567890";
const SAAS: &str = "https://api.apifox.com";
const GRANTED: &[&str] = &["project.read", "project.write", "storage", "secrets", "vcs.read", "net:api.apifox.com"];
/// The opened project an upload belongs to: its file holds the answers.
const SCOPE: &str = "/home/dev/shop";

/// Gives `mock` a token for one server address, stored under that normalized address's own name.
fn token_for(mock: &MockHost, url: &str, token: &str) {
    let name = server_secret_name(url).expect("the test URL is a server address");
    mock.set_secret(&name, token);
}

/// What the host ended up putting in the `Authorization` header, so a test can say which token left.
fn auth_of(request: &HttpRequest) -> String {
    request.headers.iter().find(|(name, _)| name == "Authorization").map(|(_, value)| value.clone()).unwrap_or_default()
}

/// A mock with `scope` open and the plugin's capabilities granted: the answer file is read and
/// written inside the opened project, so every upload test needs one.
fn granted_host(scope: &str) -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(scope));
    token_for(&mock, SAAS, TOKEN);
    mock
}

/// An upload over a document built without a class table: the questions, the request and the answer
/// are the same, and these tests are about nothing else.
fn send(routes: &[Route], title: &str) -> Result<String, Error> {
    send_at(SCOPE, routes, title)
}

fn send_at(scope: &str, routes: &[Route], title: &str) -> Result<String, Error> {
    rows_at(scope, routes, title).0
}

/// The same run as the line it ends with and the batches it reported on the way: the rows are what the
/// table keeps after [`code2api::apifox::Outcome::line`] has flattened the counts into one sentence.
fn rows_at(scope: &str, routes: &[Route], title: &str) -> (Result<String, Error>, Vec<(String, Outcome)>) {
    let mut rows: Vec<(String, Outcome)> = Vec::new();
    let line = upload(
        scope,
        routes,
        title,
        &mut |list, under, models| {
            let (mut doc, skipped) = document(list, title, under);
            // The models' own folder is written by `openapi`; here it is only said back, so a test can
            // see which answer the upload handed to the document builder.
            doc["info"]["x-test-models-under"] = json!(models);
            Built { doc, skipped, notes: Vec::new() }
        },
        &mut |label, outcome| rows.push((label.to_string(), outcome.clone())),
    );
    (line, rows)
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
    let mock = granted_host(SCOPE);
    for answer in answers {
        mock.answer_next_prompt(*answer);
    }
    mock
}

/// What Apifox answers the project list with, so the picker has rows: one numeric id as a number,
/// one as a string, one with no team.
const LIST: &str = r#"{"data":[
  {"id":1024,"name":"宠物店ERP","team":{"id":1,"name":"默认团队"}},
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

/// The answers this project's file holds: read back the way the next upload reads them.
fn answers(scope: &str) -> Mapping {
    Mapping::load(scope).unwrap_or_default()
}

/// The file an earlier upload wrote, put there by hand.
fn wrote(mock: &MockHost, answers: &str) {
    mock.add_file(PATH, answers);
}

/// The same with answers written on the settings page. A question the page has answered is not
/// asked, so the prompts scripted here but never read are the proof it was skipped.
fn configured(prompts: &[Option<&[&str]>], settings: &[(&str, &str)]) -> MockHost {
    let mock = granted_host(SCOPE);
    for answer in prompts {
        mock.answer_next_prompt(*answer);
    }
    for (key, value) in settings {
        mock.set_setting(key, value);
    }
    mock
}

/// [`configured`] with a capability list of its own: a private deployment is a second host the
/// user has to allow, and the mock refuses a request the plugin was not granted.
fn granted(prompts: &[Option<&[&str]>], settings: &[(&str, &str)], capabilities: &[&str]) -> MockHost {
    let mock = MockHost::install().with_capabilities(capabilities);
    mock.set_project_root(Some(SCOPE));
    token_for(&mock, SAAS, TOKEN);
    for answer in prompts {
        mock.answer_next_prompt(*answer);
    }
    for (key, value) in settings {
        mock.set_setting(key, value);
    }
    if settings.contains(&("server", "\"private\"")) {
        let url = settings
            .iter()
            .find(|(key, _)| *key == "baseUrl")
            .and_then(|(_, value)| serde_json::from_str::<String>(value).ok());
        if let Some(url) = url.filter(|url| server_secret_name(url).is_some()) {
            token_for(&mock, &url, TOKEN);
        }
    }
    mock
}

fn counters(created: u32, updated: u32, ignored: u32, failed: u32, errors: Value) -> HttpResponse {
    let body = json!({ "data": { "counters": {
        "endpointCreated": created, "endpointUpdated": updated, "endpointIgnored": ignored, "endpointFailed": failed,
    }, "errors": errors } });
    HttpResponse { status: 200, headers: vec![], body: body.to_string().into_bytes() }
}

/// An import answer that counts the data models too: [`counters`] leaves them at zero, and a table that
/// shows the two kinds apart needs an answer where they differ.
fn tallied(endpoints: [u32; 4], models: [u32; 4], errors: Value) -> HttpResponse {
    let body = json!({ "data": { "counters": {
        "endpointCreated": endpoints[0], "endpointUpdated": endpoints[1],
        "endpointIgnored": endpoints[2], "endpointFailed": endpoints[3],
        "schemaCreated": models[0], "schemaUpdated": models[1],
        "schemaIgnored": models[2], "schemaFailed": models[3],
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

    // The answers land in the project's own file, where the next run reads them and a person can
    // read them too.
    let kept = answers(SCOPE);
    assert_eq!(kept.project.value, "1024");
    assert_eq!(kept.project.named, "宠物店ERP", "an id is written with the name Apifox shows for it");
    assert_eq!(kept.overwrite, "AUTO_MERGE");
    assert_eq!(kept.schema_overwrite, "AUTO_MERGE", "the models were asked about apart");
    assert!(kept.moved.is_empty(), "the setting answered it, so nothing was written");
    assert_eq!(kept.rows.iter().map(|row| row.module.as_str()).collect::<Vec<_>>(), ["core"], "per module");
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
    assert_eq!(answers(SCOPE).project.value, "2048");
}

/// The project command: it lists again even when an answer is written, and dismissing the pick
/// leaves the written one in place. The name comes from Apifox's list, beside the id.
#[test]
fn choosing_the_project_again_relists_and_a_dismissed_pick_changes_nothing() {
    let mock = granted_host(SCOPE);
    wrote(&mock, "project = \"2048\"   # 演示项目\n");
    mock.on_fetch(|_| Ok(projects_response()));
    mock.answer_next_prompt(Some(&["1024"]));
    assert_eq!(choose_project(SCOPE).unwrap(), "本项目的接口上传到 Apifox 项目 「宠物店ERP」(1024)。");
    let kept = answers(SCOPE);
    assert_eq!(kept.project.value, "1024");
    assert_eq!(kept.project.named, "宠物店ERP", "the list is where the name comes from");
    let written = host::project_of(SCOPE).unwrap().read_file(PATH).unwrap();
    assert!(written.contains("# 宠物店ERP"), "{written}");
    assert!(!written.contains("演示项目"), "the old comment goes with the old id: {written}");

    mock.answer_next_prompt(None);
    assert_eq!(choose_project(SCOPE).unwrap(), "未更改，本项目仍上传到 Apifox 项目 「宠物店ERP」(1024)。");
    assert_eq!(answers(SCOPE).project.value, "1024");
}

/// The settings page's 「打开上传对应关系文件」: a project that never uploaded is given the blank
/// manual so there is something to edit; a project that has one is taken to it, unchanged.
#[test]
fn opening_the_answer_file_writes_the_blank_manual_once() {
    let mock = granted_host(SCOPE);
    assert_eq!(
        open_mapping(SCOPE).unwrap(),
        "这个工程还没写过去处：新建了空的 .openidea/code2api.toml，也可以什么都不填、上传时选。"
    );
    assert_eq!(mock.opened_locations(), [("/home/dev/shop/.openidea/code2api.toml".to_string(), 0, 0)]);
    let written = host::project_of(SCOPE).unwrap().read_file(PATH).unwrap();
    assert!(written.contains("[[module]]"), "the blank file says what the keys mean: {written}");
    assert!(!answers(SCOPE).filled(), "and answers nothing itself");

    wrote(&mock, "project = \"2048\"\n");
    assert_eq!(open_mapping(SCOPE).unwrap(), "已打开 .openidea/code2api.toml：改完直接上传就按改后的走。");
    assert_eq!(answers(SCOPE).project.value, "2048", "the button never overwrites what is there");
}

/// What an older version kept in the plugin's own store is the file's starting point, and it is gone
/// once the file has taken it — so a row deleted afterwards really does ask again.
#[test]
fn answers_an_older_version_kept_move_into_the_file_and_go_away() {
    let mock = granted_host(SCOPE);
    for (key, value) in [
        ("project@home/dev/shop", "1024"),
        ("project-name@home/dev/shop", "宠物店ERP"),
        ("overwrite@home/dev/shop", "AUTO_MERGE"),
        ("schema-overwrite@home/dev/shop", "AUTO_MERGE"),
        ("targets@home/dev/shop", r#"{"core":{"project":"1024","endpoint":7001,"named":{"endpoint":"后端/仓库"}}}"#),
    ] {
        host::storage::set(key, value).unwrap();
    }
    mock.answer_next_prompt(Some(&["7002"]));
    mock.answer_next_prompt(Some(&["root"]));
    mock.answer_next_prompt(Some(&["go"]));
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    let two = vec![route("/basic/operator/pageList", "POST"), in_module("/basic/order/list", "GET", "api", "Order")];
    send(&two, "shop").unwrap();

    let kept = answers(SCOPE);
    assert_eq!(kept.project.value, "1024", "the project it used before");
    assert_eq!(kept.project.named, "宠物店ERP", "with the name the old store kept beside it");
    assert_eq!(kept.overwrite, "AUTO_MERGE");
    assert_eq!(kept.row_for("core").unwrap().folder.value, "7001", "the placement the old store held");
    assert_eq!(kept.row_for("api").unwrap().folder.value, "7002", "besides the one asked now");
    let left = mock.storage();
    assert!(
        left.keys().all(|key| key.starts_with("trust-")),
        "the old keys are dropped once the file has them, leaving only what a person agreed to: {left:?}"
    );
}

/// A fresh checkout of a repository this machine has answered for: the remote's memory starts the
/// run, so only the go-ahead is asked, and the file is what gets written back — the memory then
/// follows the file, module rows and all.
#[test]
fn a_new_clone_of_a_known_remote_starts_from_the_answers_it_remembers() {
    let mock = granted_host(SCOPE);
    mock.set_vcs_remotes(&[("origin", "git@github.com:acme/erp.git")]);
    let seed = Mapping {
        project: Cell { value: "2048".into(), named: "演示项目".into() },
        overwrite: "OVERWRITE_EXISTING".into(),
        schema_overwrite: "OVERWRITE_EXISTING".into(),
        ..Default::default()
    };
    host::storage::set("remote-github.com/acme/erp", &seed.text()).unwrap();
    // The go-ahead is the only answer scripted: were anything else asked, it would consume this one
    // and the rest would be dismissed, and the upload would stop before sending.
    mock.answer_next_prompt(Some(&["go"]));
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    let sent = imports(&mock).remove(0);
    assert_eq!(sent.url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    let body: Value = serde_json::from_slice(&sent.body.unwrap()).unwrap();
    assert_eq!(body["options"]["endpointOverwriteBehavior"], "OVERWRITE_EXISTING");

    let kept = answers(SCOPE);
    assert_eq!(kept.project.value, "2048", "the remembered answer is now the project's own file");
    assert_eq!(kept.project.named, "演示项目", "and stays readable beside its id");
    let cache = mock.storage();
    let said = cache.get("remote-github.com/acme/erp").expect("the memory is kept under the remote's key");
    assert!(said.contains("module = \"core\""), "the module row the run wrote is in it too: {said}");
}

/// A project that speaks for itself is not overruled by memory: the file's answers are what the
/// upload takes, however the remote's store disagrees.
#[test]
fn an_answer_file_of_its_own_outranks_the_remote_memory() {
    let mock = granted_host(SCOPE);
    mock.set_vcs_remotes(&[("origin", "https://github.com/acme/erp")]);
    host::storage::set(
        "remote-github.com/acme/erp",
        "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\n",
    )
    .unwrap();
    wrote(&mock, "project = \"2048\"\n");
    mock.answer_next_prompt(Some(&["OVERWRITE_EXISTING"]));
    mock.answer_next_prompt(Some(&["OVERWRITE_EXISTING"]));
    mock.answer_next_prompt(Some(&["go"]));
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    assert_eq!(
        imports(&mock)[0].url,
        "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN",
        "the file's project, not the memory's"
    );
    assert_eq!(answers(SCOPE).project.value, "2048");
}

/// 清除全部重来 takes the memory with the file: the next clone of the repository is asked again
/// rather than re-seeded from what was just thrown away.
#[test]
fn clearing_everything_forgets_the_remote_memory_too() {
    let mock = granted_host(SCOPE);
    mock.set_vcs_remotes(&[("origin", "git@github.com:acme/erp.git")]);
    wrote(&mock, "project = \"2048\"\n");
    host::storage::set("remote-github.com/acme/erp", "project = \"2048\"\n").unwrap();
    assert_eq!(
        forget_answers(SCOPE).unwrap(),
        "已清空 .openidea/code2api.toml，连同本仓库在这台机器上记下的答案：下次上传会重新问。\
         设置页里写死的目录和导入方式仍按设置页走。"
    );
    assert!(!answers(SCOPE).filled());
    assert!(mock.storage().is_empty(), "nothing is left to seed the next run from");
}

/// The answers live in the project, so another workspace starts blank: its questions are asked
/// again, and dismissing one leaves that project without a file rather than reusing the first one's.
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

    let other = granted_host("/home/dev/other");
    replies_with(&other, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send_at("/home/dev/other", &routes(), "other").unwrap(), "已取消上传。");
    assert_eq!(imports(&other).len(), 0, "the other workspace asks for its own project");
    assert!(!Mapping::written("/home/dev/other"), "a dismissed question writes nothing");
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
    let kept = answers(SCOPE);
    assert_eq!(kept.schema_overwrite, "AUTO_MERGE");
    assert!(kept.moved.is_empty(), "the conservative answer is sent, not remembered");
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
    assert_eq!(answers(SCOPE).moved, "MOVE");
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

/// Every row of the project's own file sends its own document to its own project, folder, data
/// model folder and branch. Two modules never travel in one import.
#[test]
fn a_mapped_module_is_uploaded_where_its_row_says() {
    let mock = answered(&ASKS);
    wrote(
        &mock,
        "[[module]]\nmodule = \"core\"\nproject = \"1024\"   # 宠物店ERP\napifox-module = \"77\"\n\
         folder = \"后端\"\nschema-folder = \"501\"\nbranch = \"9\"\n\n[[module]]\n\
         module = \"api\"\nproject = \"2048\"\nfolder = \"接口\"\n",
    );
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
    assert!(line.contains("core → 「宠物店ERP」(1024)，目录「后端」：接口 新增 1、更新 0、跳过 0"), "said: {line}");
    assert!(line.contains("api → 2048，目录「接口」：接口 新增 1、更新 0、跳过 0"), "said: {line}");
}

/// Two modules with two rows: the answer file that makes one upload run twice.
const TWO_ROWS: &str = "[[module]]\nmodule = \"core\"\nproject = \"1024\"\nfolder = \"后端\"\n\
                        schema-folder = \"501\"\n\n[[module]]\nmodule = \"api\"\nproject = \"2048\"\nfolder = \"接口\"\n";

/// The two halves of that run, so a batch is told from the other by the project its URL names.
fn two_routes() -> Vec<Route> {
    vec![route("/basic/operator/pageList", "POST"), in_module("/basic/order/list", "GET", "api", "Order")]
}

/// Each batch is handed to the table as it answers, in the order it was sent, with the counts the
/// balloon adds into one sentence. The models are counted apart: a run that filed every interface and
/// lost one type is not the flat 新增 3 the summary reads as — and the rows are worth keeping even
/// though the run ends by complaining.
#[test]
fn each_batch_is_reported_as_it_answers() {
    let mock = answered(&ASKS);
    wrote(&mock, TWO_ROWS);
    let first = tallied([2, 1, 0, 0], [3, 0, 0, 1], json!([{"message": "模型 X 导入失败"}]));
    let second = tallied([0, 0, 3, 0], [0, 2, 0, 0], json!([]));
    mock.on_fetch(move |request| {
        if request.url.ends_with("/api/v1/user-projects") {
            return Ok(projects_response());
        }
        Ok(match request.url.contains("projects/2048") {
            true => second.clone(),
            false => first.clone(),
        })
    });
    let (line, rows) = rows_at(SCOPE, &two_routes(), "shop");
    let error = line.unwrap_err().to_string();
    assert!(error.starts_with("部分接口没有导入成功"), "said: {error}");

    assert_eq!(
        rows.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(),
        ["core → 「宠物店ERP」(1024)，目录「后端」", "api → 2048，目录「接口」"],
        "the rows carry the same names the summary uses"
    );
    let (core, api) = (&rows[0].1, &rows[1].1);
    assert_eq!((core.created, core.updated, core.ignored, core.failed), (2, 1, 0, 0));
    assert_eq!((core.models_created, core.models_failed), (3, 1), "数据模型 travels apart from 接口");
    assert_eq!(core.errors, ["模型 X 导入失败"], "and its errors are the batch's own");
    assert_eq!((api.created, api.updated, api.ignored), (0, 0, 3), "a batch that changed nothing says 跳过");
    assert_eq!(api.models_updated, 2);
    assert!(api.errors.is_empty() && api.models_failed == 0, "the other batch says nothing about this one");
}

/// A batch that never answered is a row of its own: the ones before it landed, and what stopped this
/// one is written down rather than left in the error the balloon flashes once.
#[test]
fn a_batch_that_never_answers_is_reported_with_the_reason() {
    let mock = answered(&ASKS);
    wrote(&mock, TWO_ROWS);
    let refused = HttpResponse {
        status: 403,
        headers: vec![],
        body: r#"{"errorMessage":"No project maintainer privilege"}"#.as_bytes().to_vec(),
    };
    mock.on_fetch(move |request| {
        if request.url.ends_with("/api/v1/user-projects") {
            return Ok(projects_response());
        }
        Ok(match request.url.contains("projects/2048") {
            true => refused.clone(),
            false => tallied([2, 1, 0, 0], [0, 0, 0, 0], json!([])),
        })
    });
    let (line, rows) = rows_at(SCOPE, &two_routes(), "shop");
    let error = line.unwrap_err().to_string();
    assert!(error.contains("前面 1 批已导入"), "said: {error}");

    assert_eq!(rows.len(), 2, "the batch that landed and the one that did not");
    assert_eq!(rows[1].0, "api → 2048，目录「接口」", "named as its successful twin is");
    assert_eq!(rows[0].1.created, 2, "the first batch keeps its own counts");
    assert_eq!((rows[1].1.created, rows[1].1.updated, rows[1].1.ignored), (0, 0, 0), "nothing was filed");
    assert_eq!(rows[1].1.failed, 0, "no interface failed: the request never reached Apifox");
    assert_eq!(rows[1].1.errors.len(), 1, "one reason, said once");
    let said = &rows[1].1.errors[0];
    assert!(said.starts_with("这批没有导入成功"), "said: {said}");
    assert!(said.contains("No project maintainer privilege"), "and the answer it refused with: {said}");
}

/// A row speaks for the modules under it, so one block covers a whole subtree — and a row switched
/// off covers nothing, leaving the module to the questions above it.
#[test]
fn a_row_covers_the_modules_below_it_and_a_disabled_row_covers_nothing() {
    let mock = answered(&ASKS);
    wrote(&mock, "[[module]]\nmodule = \"common\"\nproject = \"1024\"\nfolder = \"公共\"\n");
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

    let mock = answered(&ASKS);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nenabled = false\nproject = \"2048\"\n");
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(
        imports(&mock)[0].url,
        "https://api.apifox.com/v1/projects/1024/import-openapi?locale=zh-CN",
        "the answer from the project question, not the row's"
    );
}

/// A controller whose `@module` tag names a module no row covers is not a decision this plugin makes
/// on its own — the tag was written to send it somewhere else. The rows are the project's file, so it
/// can add them and open the file instead of pointing at a page.
#[test]
fn a_tagged_module_no_row_covers_adds_its_row_and_stops() {
    let named = || {
        let mut one = route("/mini/order/list", "GET");
        one.module = "门店端".to_string();
        one.file = "api/mall-api/src/main/java/com/shop/MiniController.java".to_string();
        one
    };
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["rows"][..])]);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nproject = \"1024\"\n");
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(
        send(&[named()], "shop").unwrap(),
        "已在 .openidea/code2api.toml 里为 「门店端」 各加一行并打开了这个文件：写上各自的去处，然后重新上传。"
    );
    assert!(imports(&mock).is_empty(), "nothing went out while the mapping was missing");
    assert_eq!(mock.opened_locations(), [("/home/dev/shop/.openidea/code2api.toml".to_string(), 0, 0)]);
    let written = answers(SCOPE);
    assert_eq!(
        written.rows.iter().map(|row| row.module.as_str()).collect::<Vec<_>>(),
        ["core", "门店端"],
        "asked for, not answered for"
    );
    let row = written.row_for("门店端").unwrap();
    assert!(row.project.value.is_empty() && row.folder.value.is_empty(), "an empty row to fill in: {row:?}");

    // Answered "upload it with the rest" is the old single-module behaviour, kept on purpose.
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["default"][..]), Some(GO)]);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nproject = \"1024\"\n");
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

/// A module the source never named is not a missing mapping: without a row it follows the answers
/// above it, as it did before the file existed.
#[test]
fn a_code_module_with_no_row_and_no_module_tag_uses_the_default_target() {
    let mock = answered(&ASKS);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nproject = \"1024\"\n");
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

/// 没有变化 covers both kinds, so it is only true when both came back empty: a round that left every
/// interface alone and rewrote three data models changed the project, and saying otherwise is how a
/// person stops reading the balloon.
#[test]
fn a_run_that_only_touched_the_models_does_not_say_nothing_changed() {
    let mock = configured(
        &[Some(PROJECT), Some(GO)],
        &[("overwrite", "\"AUTO_MERGE\""), ("schemaOverwrite", "\"AUTO_MERGE\"")],
    );
    replies_with(&mock, tallied([0, 0, 0, 0], [0, 3, 0, 0], json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 0、更新 0、跳过 0；数据模型 新增 0、更新 3、跳过 0");
}

/// The four lists a target is picked from, answered as Apifox answers them. The interface tree is
/// nested, since that is how the folder call returns it; the model tree has two roots, so a pick of
/// one of them cannot be confused with the other.
const ENDPOINTS: &str = r#"{"data":[{"id":6492412,"name":"根目录","children":[{"id":7001,"name":"后端","children":[{"id":7002,"name":"仓库"}]}]}]}"#;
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
    let kept = answers(SCOPE);
    let row = kept.row_for("core").expect("the module got its own row");
    assert_eq!(row.folder.value, "7001", "remembered for this module");
    assert_eq!(row.schema_folder.value, "2185442");

    // The second upload of the same module asks nothing and sends the same place.
    mock.answer_next_prompt(Some(&["go"]));
    let before = mock.requests().len();
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.requests().len() - before, 1, "no list is read again: {:?}", urls(&mock));
    let again = imports(&mock).pop().unwrap();
    assert_eq!(options(&again)["targetEndpointFolderId"], json!(7001), "the same place, without asking");
}

/// 接口目录 answered with 根目录 is an answer worth writing down: that root is a node of Apifox's tree
/// with an id of its own, so the row carries it and the next upload reads a placement instead of a
/// blank it has to explain. 数据模型目录 gets no such id — its top level is the folders themselves.
#[test]
fn the_endpoint_root_is_remembered_by_its_id() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["root"]), Some(&["2185442"]), Some(GO)]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();

    let sent = imports(&mock).remove(0);
    assert_eq!(options(&sent)["targetEndpointFolderId"], json!(6492412), "the tree's one root, by its id");
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("OperatorController"),
        "and the controllers still hang right under it"
    );
    let kept = answers(SCOPE);
    let row = kept.row_for("core").expect("the module got its own row");
    assert_eq!((row.folder.value.as_str(), row.folder.named.as_str()), ("6492412", "根目录"));

    // The blank cell meant the same thing; the filled one says it without reading the tree again.
    mock.answer_next_prompt(Some(&["go"]));
    let before = mock.requests().len();
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.requests().len() - before, 1, "no list is read again: {:?}", urls(&mock));
    assert_eq!(options(&imports(&mock).pop().unwrap())["targetEndpointFolderId"], json!(6492412));
}

/// A row of the project's file may say a directory in words: the id is looked up in Apifox's tree, so
/// nobody has to hunt for numbers to write the file by hand.
#[test]
fn a_row_that_names_a_folder_sends_the_id_that_folder_has() {
    let mock = answered(&ASKS);
    wrote(
        &mock,
        "[[module]]\nmodule = \"core\"\nfolder = \"后端/仓库\"\nschema-folder = \"公共\"\nbranch = \"main\"\n",
    );
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    let body = options(&sent);
    assert_eq!(body["targetEndpointFolderId"], json!(7002), "根目录/后端/仓库");
    assert_eq!(body["targetSchemaFolderId"], json!(2185443), "后端/公共");
    assert_eq!(body["targetBranchId"], json!(1572235));
    assert_eq!(
        carried(&sent)["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"],
        json!("OperatorController"),
        "the row's name became an id, so the document keeps only the controller"
    );
}

/// A row naming 订单 while the tree holds two folders of that name has not answered where the batch
/// goes: guessing the first would file interfaces where nobody meant them, so the run asks and the
/// pick rewrites the row with the id it landed on.
#[test]
fn a_folder_name_the_tree_meets_twice_becomes_a_question() {
    let mock = answered(&[Some(PROJECT), Some(MERGE), Some(MERGE), Some(&["8003"]), Some(&["root"]), Some(GO)]);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nfolder = \"订单\"\n");
    let tree = r#"{"data":[{"id":7000,"name":"根目录","children":[
        {"id":8001,"name":"订单"},
        {"id":8002,"name":"其它","children":[{"id":8003,"name":"订单"}]}
    ]}]}"#;
    let bodies = [
        ("/api/v1/user-projects", LIST),
        ("/api-detail-folders", tree),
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
        Ok(counters(1, 0, 0, 0, json!([])))
    });
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(
        options(&sent)["targetEndpointFolderId"],
        json!(8003),
        "the one the person picked, not whichever the tree happened to list first"
    );
    let kept = answers(SCOPE);
    let row = kept.row_for("core").expect("the row was rewritten");
    assert_eq!(row.folder.value, "8003", "asked once, answered from then on");
    assert_eq!(row.folder.named, "根目录/其它/订单");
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
        Some(&["会员端"]),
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
        json!("会员端/OperatorController"),
        "one layer for the new directory, one for the controller"
    );
    assert_eq!(
        answers(SCOPE).row_for("core").unwrap().folder.value,
        "根目录/会员端",
        "the row remembers the layer asked for, not the folder it hangs off"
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
        answers(SCOPE).row_for("core").expect("the module got its row").schema_folder.value.is_empty(),
        "the root is the row's own blank cell, so the next upload of this module asks nothing"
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
    let kept = answers(SCOPE);
    let row = kept.row_for("core").unwrap();
    assert_eq!(row.folder.value, "7001", "a folder that exists is remembered by its id");
    assert_eq!(row.schema_folder.value, "后端/控制器模型", "a layer that has to be built by its path");
}

/// The same answer with no parent chosen is a directory at the data models' root, and a slashed name
/// is not filed as a path there the way it is for interfaces: the row keeps the name the folder ends
/// up with, so the next upload sends that folder instead of asking for the layer again.
#[test]
fn a_model_directory_built_at_the_root_is_remembered_by_its_own_name() {
    let mock = answered(&[
        Some(PROJECT),
        Some(MERGE),
        Some(MERGE),
        Some(&["7001"]),
        Some(&["new"]),
        Some(&["mall/后台模型"]),
        Some(&["root"]),
        Some(GO),
    ]);
    listing(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let sent = imports(&mock).pop().unwrap();
    assert_eq!(options(&sent).get("targetSchemaFolderId"), None, "no parent: the models' own root");
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!("mall/后台模型"), "this upload builds it");
    let kept = answers(SCOPE);
    assert_eq!(kept.row_for("core").unwrap().schema_folder.value, "后台模型");
}

/// An answer is written into the file the moment it is given, and the row it writes can read back as
/// a placement of its own: a name the tree already has resolves to its id, where the answer said
/// 新建. Both routes of a module must still travel together, or one controller is imported twice
/// into two places — which a real upload did to a `@module` tagged controller.
#[test]
fn a_module_travels_as_one_batch_even_when_its_answer_resolves_to_an_id() {
    let mock = answered(&[
        Some(PROJECT),
        Some(MERGE),
        Some(MERGE),
        Some(&["7001"]),
        Some(&["new"]),
        Some(&["后端/宠物店"]),
        Some(&["root"]),
        Some(GO),
    ]);
    listing(&mock, counters(4, 0, 0, 0, json!([])));
    send(
        &[
            in_module("/core/a", "POST", "core", "Asset"),
            in_module("/core/b", "GET", "core", "Asset"),
            in_module("/mini/a", "GET", "门店端", "Mini"),
            in_module("/mini/b", "POST", "门店端", "Mini"),
        ],
        "shop",
    )
    .unwrap();
    let sent = imports(&mock);
    assert_eq!(sent.len(), 1, "one destination, one import: {} went out", sent.len());
    assert_eq!(
        carried(&sent[0])["paths"].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["/core/a", "/core/b", "/mini/a", "/mini/b"],
        "both modules, together"
    );
    let kept = answers(SCOPE);
    assert_eq!(
        kept.rows.iter().map(|row| row.module.as_str()).collect::<Vec<_>>(),
        ["core", "门店端"],
        "the answer is remembered for each module that was carried by it"
    );
}

/// The answer about a directory that did not exist yet has to outlive the upload that made it: the
/// next one finds that path in the tree Apifox has now, and lands inside it instead of beside it.
#[test]
fn a_directory_the_last_upload_made_is_where_the_next_one_lands() {
    let first = answered(&[
        Some(PROJECT),
        Some(MERGE),
        Some(MERGE),
        Some(&["7001"]),
        Some(&["new"]),
        Some(&["控制器模型"]),
        Some(&["2185442"]),
        Some(GO),
    ]);
    listing(&first, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let written = answers(SCOPE).text();

    let next = granted_host(SCOPE);
    wrote(&next, &written);
    next.answer_next_prompt(Some(&["go"]));
    let lists = [
        ("/api/v1/user-projects", LIST),
        ("/api/v1/api-detail-folders", ENDPOINTS),
        ("/modules", ONE_MODULE),
        ("/sprint-branches", MAIN_ONLY),
    ];
    let grown = r#"{"data":[{"id":2185441,"name":"宠物店"},
        {"id":2185442,"name":"后端","children":[{"id":2185443,"name":"公共"},{"id":2185444,"name":"控制器模型"}]}]}"#;
    next.on_fetch(move |request| {
        for (part, body) in lists {
            if request.url.contains(part) {
                return Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() });
            }
        }
        if request.url.contains("/api-schema-folders") {
            return Ok(HttpResponse { status: 200, headers: vec![], body: grown.as_bytes().to_vec() });
        }
        Ok(counters(1, 0, 0, 0, json!([])))
    });
    send(&routes(), "shop").unwrap();
    let sent = imports(&next).pop().unwrap();
    assert_eq!(options(&sent)["targetSchemaFolderId"], json!(2185444), "inside the layer, not under its parent");
    assert_eq!(carried(&sent)["info"]["x-test-models-under"], json!(""), "it exists now, so no layer is named");
}

/// A row may pin the models' folder instead of being asked: a name the tree has is an id,
/// one it does not is a directory this upload builds under the models' root.
#[test]
fn a_row_naming_a_model_folder_the_tree_lacks_builds_it_without_asking() {
    let mock = answered(&ASKS);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nfolder = \"后端/仓库\"\nschema-folder = \"新模型\"\n");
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
    let mock = answered(&ASKS);
    wrote(&mock, "[[module]]\nmodule = \"core\"\nfolder = \"后端/仓库\"\nschema-folder = \"后端/公共\"\n");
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

/// 每次问我 leaves the question open on the page: it is asked once, and the answer goes in the
/// project's file — where the next upload reads it instead of asking, and where 清除全部重来 takes it
/// back away.
#[test]
fn being_asked_every_time_asks_once_and_writes_the_answer() {
    let mock = configured(&ASKS, &[("overwrite", "\"ASK\"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    assert_eq!(answers(SCOPE).overwrite, "AUTO_MERGE", "written where a person can read and correct it");

    let before = mock.requests().len();
    mock.answer_next_prompt(Some(&["go"]));
    send(&routes(), "shop").unwrap();
    assert_eq!(mock.requests().len() - before, 1, "so the next upload asks nothing: {:?}", urls(&mock));

    forget_answers(SCOPE).unwrap();
    assert_eq!(send(&routes(), "shop").unwrap(), "已取消上传。", "and clearing it leaves the question again");
}

#[test]
fn a_folder_in_the_settings_files_every_controller_under_it() {
    let mock = configured(&ASKS, &[("folder", "\" 后端/mall/ \"")]);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    send(&routes(), "shop").unwrap();
    let body: Value = serde_json::from_slice(&imports(&mock).remove(0).body.unwrap()).unwrap();
    let doc: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert_eq!(doc["paths"]["/basic/operator/list"]["get"]["x-apifox-folder"], "后端/mall/OperatorController");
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

    let mock = answered(&[Some(&["mall"][..])]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("不是项目 ID"), "said: {error}");
    assert!(mock.requests().iter().any(|r| r.url.ends_with("/api/v1/user-projects")), "the list was tried");
    assert!(imports(&mock).is_empty(), "nothing was uploaded");
}

#[test]
fn a_refused_permission_is_stopped_at_instead_of_being_asked_around() {
    let mock = granted(&[], &[], &["project.read", "storage", "secrets"]);
    for answer in &ASKS {
        mock.answer_next_prompt(*answer);
    }
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("api.apifox.com"), "said: {error}");
    assert!(error.contains("权限"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1, "and once: the page is where this is fixed");
    assert_eq!(mock.fetches(), 0);
    assert!(!Mapping::written(SCOPE), "no half-asked answer was written to the project");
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
    let mock = answered(&[Some(&["mall"][..])]);
    replies_without_list(&mock, counters(1, 0, 0, 0, json!([])));
    let error = send(&routes(), "shop").unwrap_err();
    assert!(matches!(error, Error::Invalid(_)), "got {error:?}");
    assert!(format!("{error}").contains("不是项目 ID"), "said: {error}");
    assert_eq!(imports(&mock).len(), 0);
}

/// The answers a run where the user answered everything left in `scope`'s own file.
fn remembered_for(scope: &str, project: &str, decision: &str) -> MockHost {
    let mock = granted_host(scope);
    wrote(&mock, &format!("project = \"{project}\"\noverwrite = \"{decision}\"\nschema-overwrite = \"{decision}\"\n"));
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
    let kept = answers(SCOPE);
    assert!(kept.project.value.is_empty(), "the refused project is not used again");
    assert_eq!(kept.overwrite, "OVERWRITE_EXISTING", "the import mode was not the problem");
}

#[test]
fn a_refused_token_keeps_the_project_remembered() {
    let mock = remembered("1024", "AUTO_MERGE");
    replies_with(&mock, HttpResponse { status: 401, headers: vec![], body: "Unauthorized Error".as_bytes().to_vec() });
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("401"), "said: {error}");
    assert_eq!(answers(SCOPE).project.value, "1024", "a 401 is about the token, not the project");
}

#[test]
fn forgetting_answers_brings_the_first_question_back() {
    let _mock = remembered("1024", "AUTO_MERGE");
    assert_eq!(
        forget_answers(SCOPE).unwrap(),
        "已清空 .openidea/code2api.toml：下次上传会重新问。设置页里写死的目录和导入方式仍按设置页走。"
    );
    assert!(!answers(SCOPE).filled(), "every answer is gone, and nothing else the plugin kept");
    // The project question is asked again, and it is a pick this time: the answer meant for the
    // go-ahead is not one of its rows, so it cannot land anywhere but the project.
    let mock = granted_host(SCOPE);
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
        forget_answers(SCOPE).unwrap(),
        "已清空 .openidea/code2api.toml，连同这台机器确认过的落点：下次上传会重新问。\
         设置页里写死的目录和导入方式仍按设置页走。",
        "an upload a person agreed to also agreed to a project, and starting over takes that back"
    );
    assert_eq!(forget_answers(SCOPE).unwrap(), ".openidea/code2api.toml 里没有记住任何去处，下次上传会照常问。");
}

/// The go-ahead is the one place an upload says out loud where each batch lands. Agreeing to it is what
/// makes those projects this machine's answer, and the record sits outside the repository, so the file
/// cannot hand itself a new destination.
#[test]
fn a_go_ahead_answered_leaves_its_destinations_on_the_machine() {
    let mock = remembered("1024", "AUTO_MERGE");
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "接口 新增 1、更新 0、跳过 0");
    assert_eq!(
        mock.storage().get("trust-dir-/home/dev/shop").map(String::as_str),
        Some("https://api.apifox.com|1024"),
        "the address and the project, as the go-ahead named them"
    );
}

/// A dialog nobody answered agreed to nothing: the run that stopped on a dismissed question leaves this
/// machine as unsure about the project as it was.
#[test]
fn a_dismissed_go_ahead_confirms_nothing() {
    let mock = granted_host(SCOPE);
    wrote(&mock, "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\n");
    mock.answer_next_prompt(None);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    assert_eq!(send(&routes(), "shop").unwrap(), "已取消上传。");
    assert_eq!(mock.storage().get("trust-dir-/home/dev/shop"), None, "a question dismissed is not an answer");
}

/// Picking the project from Apifox's own list is a person saying which project this is, so it counts the
/// way an answered go-ahead does, without an upload going out.
#[test]
fn choosing_the_project_agrees_to_writing_into_it() {
    let mock = granted_host(SCOPE);
    replies_with(&mock, projects_response());
    mock.answer_next_prompt(Some(&["2048"]));
    assert_eq!(choose_project(SCOPE).unwrap(), "本项目的接口上传到 Apifox 项目 「演示项目」(2048)。");
    assert_eq!(
        mock.storage().get("trust-dir-/home/dev/shop").map(String::as_str),
        Some("https://api.apifox.com|2048"),
        "the picked project needs no upload to be agreed to"
    );
}

/// The IDE fills `{{secret:…}}` in a request body with the account's real values on the way out, so
/// a document carrying one — from a scanned comment or example — is refused before anything is sent.
#[test]
fn a_document_carrying_a_secret_placeholder_is_never_sent() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    let mut leaking = route("/basic/operator/pageList", "POST");
    leaking.description = Some("密码从 {{secret:vault}} 取".to_string());
    let error = format!("{}", send(&[leaking], "shop").unwrap_err());
    assert!(error.contains("已停止上传"), "said: {error}");
    assert!(imports(&mock).is_empty(), "the batch stops before the request is built for sending");
    assert_eq!(answers(SCOPE).project.value, "1024", "the questions answered stand; only the send stops");
}

/// A path whose placeholder the rules files could not answer is not uploaded and not filed somewhere
/// guessed: it is left out of the document and counted in the answer.
#[test]
fn a_path_with_an_unresolved_placeholder_is_left_out_and_said_so() {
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
fn a_type_that_stayed_unexpanded_is_logged_and_said_nowhere_on_screen() {
    let mock = answered(&ASKS);
    replies_with(&mock, counters(1, 0, 0, 0, json!([])));
    let line = upload(
        SCOPE,
        &routes(),
        "shop",
        &mut |list, under, _models| {
            let (doc, skipped) = document(list, "shop", under);
            Built { doc, skipped, notes: vec!["com.shop.Page：项目里没有这个类型".to_string()] }
        },
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(line, "接口 新增 1、更新 0、跳过 0", "a vague source type is not a failed upload");
    let logged = mock.logs().into_iter().map(|(_, said)| said).collect::<Vec<_>>();
    assert_eq!(
        logged,
        ["code2api: 类型没能完全展开：com.shop.Page：项目里没有这个类型"],
        "the sentence belongs to the log"
    );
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
    let written = host::project_of(SCOPE).unwrap().read_file(PATH).unwrap();
    assert!(!written.contains(TOKEN), "and never written into the project's own file: {written}");
}

#[test]
fn a_refused_permission_opens_the_page_where_it_is_granted() {
    let mock = MockHost::install().with_capabilities(&["project.read", "storage", "secrets"]);
    token_for(&mock, SAAS, TOKEN);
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
    assert!(format!("{error}").contains("apifox_servers"), "said: {error}");
    assert_eq!(mock.opened_permissions(), 1, "the page it names is the one that opens");
    assert_eq!(mock.fetches(), 0);
    assert_eq!(mock.requests().len(), 0);
}

/// A token stored while the `secrets` capability is refused reads as no token at all, which is why
/// the answer names the switch next to the field rather than the field alone.
#[test]
fn a_token_the_plugin_may_not_read_is_answered_like_a_missing_one() {
    let mock = MockHost::install().with_capabilities(&["project.read", "storage", "net:api.apifox.com"]);
    token_for(&mock, SAAS, TOKEN);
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
        "令牌有效：狐哥。本项目还没有选择 Apifox 项目：用「code2api: 选择上传到哪个 Apifox 项目」，或上传时选。\
         上传的去处记在 .openidea/code2api.toml 里，可以直接改，删掉就是重新问。"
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
    assert_eq!(
        check(SCOPE).unwrap(),
        "令牌有效：狐哥。本项目上传到「演示项目」(2048)，可以访问。\
         上传的去处记在 .openidea/code2api.toml 里，可以直接改，删掉就是重新问。"
    );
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
    assert!(format!("{}", check(SCOPE).unwrap_err()).contains("apifox_servers"));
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
                {"id":7001,"name":"后端","parentId":6492412,"children":[{"id":"7002","name":"仓库","parentId":7001,"children":[]}]},
                {"id":7003,"name":"会员端","parentId":6492412}]},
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
            "根目录/后端/仓库#7002",
            "根目录/会员端#7003",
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

/// 表格那一行不必手敲：「编辑这一行」问的就是上传时那五个问题——先是传到哪个 Apifox 项目，可从
/// Apifox 的列表里点——答完格子拿到 id 和名字。
#[test]
fn a_row_of_the_table_is_filled_by_the_questions_an_upload_asks() {
    let mock = answered(&[Some(&["1024"]), Some(&["7001"]), Some(&["2185442"])]);
    wrote(
        &mock,
        "project = \"1024\"               # 宠物店ERP
[[module]]
module = \"core\"
",
    );
    listing(&mock, counters(0, 0, 0, 0, json!([])));
    let mut map = answers(SCOPE);
    let said = edit_row(SCOPE, &mut map, 0).unwrap().expect("both questions were answered");
    let row = &map.rows[0];
    assert_eq!((row.project.value.as_str(), row.project.named.as_str()), ("1024", "宠物店ERP"));
    assert_eq!(row.folder.value, "7001", "接口目录 by its id, not by a typed path");
    assert_eq!(row.folder.named, "根目录/后端", "and the path Apifox shows beside it");
    assert_eq!(row.schema_folder.value, "2185442");
    assert!(said.contains("后端") && said.contains("2185442"), "the line says where it landed: {said}");
    map.store(SCOPE).unwrap();
    assert_eq!(answers(SCOPE).rows[0].folder.value, "7001", "the file holds what the row was asked");
    assert_eq!(imports(&mock).len(), 0, "editing a row uploads nothing");
}

/// A row is only written once: the questions were answered. Closing one mid-way leaves the file
/// byte-for-byte as it was, since a half-filled row would place the next upload somewhere nobody chose.
#[test]
fn closing_the_row_edit_changes_no_answer_at_all() {
    let mock = answered(&[Some(&["1024"]), Some(&["7001"]), None]);
    wrote(
        &mock,
        "project = \"1024\"               # 宠物店ERP
[[module]]
module = \"core\"
folder = \"后端/仓库\"
",
    );
    listing(&mock, counters(0, 0, 0, 0, json!([])));
    let before = answers(SCOPE);
    let mut map = before.clone();
    assert_eq!(edit_row(SCOPE, &mut map, 0).unwrap(), None);
    assert_eq!(map, before, "the questions ran on a copy");
    assert_eq!(answers(SCOPE), before, "and the file was never rewritten");
}

/// A row that uploads to another Apifox project is asked in that project: its directories are that
/// project's, and the row keeps the id the name it was written with stands for. The project question is
/// asked first and names the row's own answer, so re-picking it is one Enter.
#[test]
fn a_row_naming_another_project_is_asked_in_that_project() {
    let mock = answered(&[Some(&["2048"]), Some(&["7001"]), Some(&["2185442"])]);
    wrote(
        &mock,
        "project = \"1024\"               # 宠物店ERP
[[module]]
module = \"core\"
project = \"演示项目\"
",
    );
    listing(&mock, counters(0, 0, 0, 0, json!([])));
    let mut map = answers(SCOPE);
    edit_row(SCOPE, &mut map, 0).unwrap().expect("answered");
    assert_eq!((map.rows[0].project.value.as_str(), map.rows[0].project.named.as_str()), ("2048", "演示项目"));
    let asked: Vec<Option<String>> = mock
        .requests()
        .iter()
        .filter(|request| request.url.contains("api-detail-folders"))
        .map(|request| request.headers.iter().find(|(key, _)| key == "X-Project-Id").map(|(_, value)| value.clone()))
        .collect();
    assert_eq!(asked, vec![Some("2048".to_string())], "the tree of 「演示项目」, not the file's default");
}

/// A folder tree of its own per Apifox project: 后端 has one id in the file's default project and
/// another in the one a row binds its module to, so reading the wrong tree shows up in what is sent.
fn trees(mock: &MockHost, import: HttpResponse) {
    let fixed = [
        ("/api/v1/user-projects", LIST.to_string()),
        ("/modules", ONE_MODULE.to_string()),
        ("/sprint-branches", MAIN_ONLY.to_string()),
    ];
    mock.on_fetch(move |request| {
        if request.url.contains("import-openapi") {
            return Ok(import.clone());
        }
        for (part, body) in &fixed {
            if request.url.contains(part) {
                return Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() });
            }
        }
        let elsewhere =
            request.headers.iter().find(|(key, _)| key == "X-Project-Id").is_some_and(|(_, value)| value == "2048");
        let body = match (request.url.contains("api-detail-folders"), elsewhere) {
            (true, true) => r#"{"data":[{"id":6492412,"name":"根目录","children":[{"id":8001,"name":"后端"}]}]}"#,
            (true, false) => ENDPOINTS,
            (false, true) => r#"{"data":[{"id":8100,"name":"模型"}]}"#,
            (false, false) => MODELS,
        };
        Ok(HttpResponse { status: 200, headers: vec![], body: body.as_bytes().to_vec() })
    });
}

/// The upload reads a row's directory names out of the tree of the project that row points at. Both
/// projects call the folder 后端; only one of them has it as 7001, and sending that id to the other
/// would file the batch in a directory nobody was ever shown.
#[test]
fn a_row_bound_to_another_project_is_placed_from_that_project_s_tree() {
    let mock = answered(&[Some(GO)]);
    wrote(
        &mock,
        "project = \"1024\"               # 宠物店ERP\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\
         \nmoved = \"KEEP\"\n\n[[module]]\nmodule = \"core\"\nproject = \"2048\"               # 演示项目\n\
         folder = \"后端\"\nschema-folder = \"模型\"\n",
    );
    trees(&mock, counters(2, 0, 0, 0, json!([])));
    let (_, rows) = rows_at(SCOPE, &routes(), "shop");

    let sent = imports(&mock);
    assert_eq!(sent.len(), 1, "one module, one import");
    assert_eq!(sent[0].url, "https://api.apifox.com/v1/projects/2048/import-openapi?locale=zh-CN");
    let body = options(&sent[0]);
    assert_eq!(body["targetEndpointFolderId"], json!(8001), "「后端」 as 2048 spells it, not the 7001 1024 has");
    assert_eq!(body["targetSchemaFolderId"], json!(8100), "and its models under 2048's own 模型");
    // The batch row names the project it actually reached, by the name the row carries beside the id.
    assert!(rows[0].0.contains("core → 「演示项目」(2048)"), "label: {}", rows[0].0);
}

/// Two rows, two Apifox projects, one folder name: both trees have a 后端 and they are not the same
/// folder. Each batch gets the id of the project it is posted to, and the placement the first module's
/// questions produced is not reused for a module that lands somewhere else.
#[test]
fn two_rows_on_two_projects_each_answer_from_their_own_lists() {
    let mock = answered(&[Some(GO)]);
    wrote(
        &mock,
        "project = \"1024\"               # 宠物店ERP\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\
         \nmoved = \"KEEP\"\n\n[[module]]\nmodule = \"core\"\nproject = \"2048\"               # 演示项目\n\
         folder = \"后端\"\n\n[[module]]\nmodule = \"api\"\nfolder = \"后端\"\n",
    );
    trees(&mock, counters(1, 0, 0, 0, json!([])));
    let said = send(&two_routes(), "shop").unwrap();

    let sent = imports(&mock);
    assert_eq!(sent.len(), 2, "one import per destination");
    let (there, here) = if sent[0].url.contains("/projects/2048/") { (0, 1) } else { (1, 0) };
    assert_eq!(options(&sent[there])["targetEndpointFolderId"], json!(8001), "2048's 后端");
    assert_eq!(
        options(&sent[here])["targetEndpointFolderId"],
        json!(7001),
        "1024's, for the row that names no project"
    );
    // Each batch says which project it reached, by the name its own row carries.
    assert!(said.contains("core → 「演示项目」(2048)") && said.contains("api → 「宠物店ERP」(1024)"), "said: {said}");
}

#[test]
fn server_spellings_normalize_to_one_credential_name() {
    let canonical = server_secret_name("https://api.apifox.com").expect("SaaS is a server");
    for spelling in [
        "https://api.apifox.com/",
        "HTTPS://API.APIFOX.COM",
        "https://api.apifox.com:443/",
        "  https://Api.Apifox.Com//  ",
    ] {
        assert_eq!(server_secret_name(spelling).as_deref(), Some(canonical.as_str()), "for {spelling:?}");
    }
    assert_ne!(server_secret_name("https://api.apifox.com:8443").unwrap(), canonical);
    assert_ne!(server_secret_name("https://apifox.corp.example").unwrap(), canonical);
    assert_ne!(
        server_secret_name("https://apifox.corp.example/sub").unwrap(),
        server_secret_name("https://apifox.corp.example").unwrap()
    );
    assert!(server_secret_name("http://api.apifox.com").is_none());
    assert!(server_secret_name("https://api.apifox.com?x=1").is_none());
}

/// The shared `apifox_token` field is no longer declared and no request names it: whatever 0.7 left
/// there, or a value the user replaces by hand, reaches no server. Every entry that could send stays
/// silent and says the current server has no token of its own.
#[test]
fn a_shared_field_value_is_never_sent_to_any_server() {
    for action in ["check", "project", "upload"] {
        let mock = MockHost::install().with_capabilities(GRANTED);
        mock.set_project_root(Some(SCOPE));
        mock.set_secret("apifox_token", TOKEN);
        mock.on_fetch(|_| Ok(HttpResponse { status: 401, headers: vec![], body: b"Unauthorized Error".to_vec() }));
        let error = match action {
            "check" => format!("{}", check(SCOPE).unwrap_err()),
            "project" => format!("{}", choose_project(SCOPE).unwrap_err()),
            _ => format!("{}", send(&routes(), "shop").unwrap_err()),
        };
        assert!(error.contains("还没有拿到 Apifox 访问令牌"), "{action}: {error}");
        assert!(mock.requests().is_empty(), "{action}: no request carried the shared token");
    }
}

/// The regression the review asked for. A token saved for the private deployment A stays A's own: the
/// shared field is replaced with the SaaS token B while the settings point at SaaS, and coming back to
/// A must send A's token only — never the B that now sits in the field A used to be bound to. A server
/// with no entry of its own is stopped before the first request.
#[test]
fn a_replaced_shared_field_does_not_follow_a_server_it_once_belonged_to() {
    let private = "https://apifox.corp.example";
    let caps = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = MockHost::install().with_capabilities(caps);
    mock.set_project_root(Some(SCOPE));
    mock.set_setting("server", "\"private\"");
    mock.set_setting("baseUrl", &format!("\"{private}/\""));
    token_for(&mock, private, "private-token");
    mock.set_secret("apifox_token", "saas-token-b");
    mock.on_fetch(move |request| {
        if request.url.starts_with(private) {
            Ok(HttpResponse { status: 200, headers: vec![], body: r#"{"data":{"id":7}}"#.as_bytes().to_vec() })
        } else {
            Ok(HttpResponse { status: 401, headers: vec![], body: b"Unauthorized Error".to_vec() })
        }
    });

    check(SCOPE).unwrap();
    assert_eq!(mock.requests().len(), 1, "one read, against the private server");
    let sent = mock.requests().remove(0);
    assert_eq!(sent.url, format!("{private}/api/v1/current-user"));
    assert_eq!(auth_of(&sent), "Bearer private-token", "A's own entry is the credential: {:?}", sent.headers);

    mock.set_setting("server", "\"saas\"");
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(mock.requests().len(), 1, "the shared field was not handed to SaaS either");
    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn a_private_token_is_not_sent_after_switching_to_saas() {
    let private = "https://apifox.corp.example";
    let caps = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = MockHost::install().with_capabilities(caps);
    mock.set_project_root(Some(SCOPE));
    mock.set_setting("server", "\"private\"");
    mock.set_setting("baseUrl", &format!("\"{private}\""));
    token_for(&mock, private, TOKEN);
    mock.on_fetch(move |request| {
        if request.url.starts_with(private) {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: r#"{"data":{"id":7,"name":"狐哥"}}"#.as_bytes().to_vec(),
            })
        } else {
            Ok(HttpResponse { status: 401, headers: vec![], body: b"Unauthorized Error".to_vec() })
        }
    });

    check(SCOPE).unwrap();
    assert_eq!(mock.requests().len(), 1);
    assert!(mock.requests()[0].url.starts_with(private));

    mock.set_setting("server", "\"saas\"");
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(
        mock.requests().len(),
        1,
        "the 401 the mock would answer was never reached, and no request went to api.apifox.com"
    );

    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn a_saas_token_is_not_sent_after_switching_to_a_private_server() {
    let private = "https://apifox.corp.example";
    let caps = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = MockHost::install().with_capabilities(caps);
    mock.set_project_root(Some(SCOPE));
    token_for(&mock, SAAS, TOKEN);
    mock.on_fetch(|_| Ok(HttpResponse { status: 401, headers: vec![], body: b"Unauthorized Error".to_vec() }));

    assert!(check(SCOPE).is_err());
    assert_eq!(mock.requests().len(), 1);
    assert!(mock.requests()[0].url.starts_with(SAAS));

    mock.set_setting("server", "\"private\"");
    mock.set_setting("baseUrl", &format!("\"{private}\""));
    let error = format!("{}", check(SCOPE).unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(mock.requests().len(), 1, "the SaaS token never reached the private server");

    let error = format!("{}", send(&routes(), "shop").unwrap_err());
    assert!(error.contains("还没有拿到 Apifox 访问令牌"), "said: {error}");
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn each_server_keeps_its_own_token_when_switching_back_and_forth() {
    let private = "https://apifox.corp.example";
    let caps = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = MockHost::install().with_capabilities(caps);
    mock.set_project_root(Some(SCOPE));
    token_for(&mock, SAAS, "saas-token");
    token_for(&mock, private, "private-token");
    mock.on_fetch(|_| {
        Ok(HttpResponse { status: 200, headers: vec![], body: r#"{"data":{"id":7}}"#.as_bytes().to_vec() })
    });

    check(SCOPE).unwrap();
    assert_eq!(auth_of(mock.requests().last().unwrap()), "Bearer saas-token");

    mock.set_setting("server", "\"private\"");
    mock.set_setting("baseUrl", &format!("\"{private}/\""));
    check(SCOPE).unwrap();
    let sent = mock.requests().last().unwrap().clone();
    assert_eq!(sent.url, format!("{private}/api/v1/current-user"));
    assert_eq!(auth_of(&sent), "Bearer private-token");

    mock.set_setting("server", "\"saas\"");
    check(SCOPE).unwrap();
    let sent = mock.requests().last().unwrap().clone();
    assert_eq!(sent.url, format!("{SAAS}/api/v1/current-user"));
    assert_eq!(auth_of(&sent), "Bearer saas-token");
}

/// What an upgrade from the shared field looks like: the token is typed in again, and it lands in the
/// current server's own entry of the group rather than in any shared name.
#[test]
fn saving_a_new_servers_token_uses_a_separate_secret_entry() {
    let private = "https://apifox.corp.example";
    let caps = &[GRANTED, &["net:apifox.corp.example"]].concat()[..];
    let mock = MockHost::install().with_capabilities(caps);
    mock.set_project_root(Some(SCOPE));
    mock.set_setting("server", "\"private\"");
    mock.set_setting("baseUrl", &format!("\"{private}\""));
    let name = server_secret_name(private).expect("private URL is a server");
    assert!(name.starts_with("apifox_servers/"), "it lives in the per-server group: {name}");
    mock.declare_secret(&name);
    mock.answer_next_prompt(Some(&["private-tok"]));
    mock.on_fetch(|_| {
        Ok(HttpResponse { status: 200, headers: vec![], body: r#"{"data":{"id":7}}"#.as_bytes().to_vec() })
    });

    let said = save_token().unwrap();
    assert!(said.contains("已为 https://apifox.corp.example 保存"), "said: {said}");
    check(SCOPE).unwrap();
    let sent = mock.requests().remove(0);
    assert!(
        sent.headers.iter().any(|(header, value)| header == "Authorization" && value == "Bearer private-tok"),
        "the new entry is the token sent: {:?}",
        sent.headers
    );

    mock.set_setting("server", "\"saas\"");
    assert!(check(SCOPE).is_err());
    assert_eq!(mock.requests().len(), 1, "the private token is not sent to SaaS");
}
