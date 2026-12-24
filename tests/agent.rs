//! The agent's end, driven the way an MCP call reaches it: no window to ask in, nobody to answer, and
//! the mock host saying what actually left the machine. What a person answers in a dialog, a model has to
//! have written in `.openidea/code2api.toml` — so these four are about what happens when it is, and when
//! it is not.

use code2api::Code2Api;
use code2api::mapping::PATH;
use openidea_plugin::HttpResponse;
use openidea_plugin::McpProvider;
use openidea_plugin::mock::MockHost;
use serde_json::{Value, json};

const SCOPE: &str = "/home/dev/shop";
const GRANTED: &[&str] = &["project.read", "project.write", "storage", "secrets", "vcs.read", "net:api.apifox.com"];

const CONTROLLER: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/operator\")\n\
     public class OperatorController {\n\
         @PostMapping(\"pageList\")\n\
         public String pageList() { return null; }\n\
         @GetMapping(\"list\")\n\
         public String list() { return null; }\n\
     }\n";

/// A handler whose doc comment carries the placeholder the IDE would swap for a real secret on the way
/// out: the reason an upload refuses a document that says `{{secret:…}`.
const LEAKING: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/wallet\")\n\
     public class WalletController {\n\
         /**\n\
          * 充值\n\
          * 密钥从 {{secret:vault}} 取\n\
          */\n\
         @PostMapping(\"charge\")\n\
         public String charge() { return null; }\n\
     }\n";

/// Every question an upload asks, answered by the project's own file: the state a first manual upload
/// leaves behind, which is what an agent drives from.
const ANSWERED: &str = "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\n\
                        moved = \"KEEP\"\n\n[[module]]\nmodule = \"core\"\nfolder = \"后端\"\n\
                        schema-folder = \"501\"\n";

/// A host with the project open, the token filled, and the answers in its file.
fn ready(files: &[(&str, &str)]) -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    mock.set_secret("apifox_token", "tok-1");
    mock.add_file(PATH, ANSWERED);
    for (path, text) in files {
        mock.add_file(path, text);
    }
    mock
}

/// The answer an import gives: one interface created, nothing lost.
fn imported() -> HttpResponse {
    let body = json!({ "data": { "counters": {
        "endpointCreated": 1, "endpointUpdated": 0, "endpointIgnored": 0, "endpointFailed": 0,
    }, "errors": [] } });
    HttpResponse { status: 200, headers: vec![], body: body.to_string().into_bytes() }
}

fn call(mock: &MockHost, tool: &str, args: Value) -> Value {
    let said = Code2Api::default().call(tool, &args.to_string(), &mock.invocation()).expect("the tool answered");
    serde_json::from_str(&said).expect("the answer is the JSON the tool says it is")
}

/// The documents that reached Apifox.
fn sent(mock: &MockHost) -> Vec<String> {
    mock.requests().into_iter().filter(|r| r.url.contains("import-openapi")).map(|r| r.url).collect()
}

/// Nothing was asked, nothing was refused: the paths the agent named go out to where the file says, and
/// the answer carries the counters the table shows.
#[test]
fn a_headless_upload_sends_the_paths_it_named_without_asking_anyone() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.on_fetch(move |_| Ok(imported()));

    let answer =
        call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList", "/basic/operator/list"] }));
    assert_eq!(
        answer["sent"],
        json!([
            { "method": "POST", "path": "/basic/operator/pageList", "module": "core" },
            { "method": "GET", "path": "/basic/operator/list", "module": "core" },
        ]),
        "a path given without a verb names every verb that path serves: {answer}"
    );
    assert_eq!(answer["batches"][0]["counts"]["created"], json!(1));
    assert_eq!(answer["batches"][0]["counts"]["errors"], json!([]));
    assert_eq!(answer["totals"]["created"], json!(1), "one answer per batch, counted over them all");
    assert_eq!(answer["said"], json!("接口 新增 1、更新 0、跳过 0"));
    assert_eq!(sent(&mock).len(), 1, "the answers were in the file, so the run asked nothing and stopped nowhere");
    assert_eq!(mock.notifications().len(), 0, "an agent reads its own answer, not a balloon");
}

/// A module nobody has placed is not a question to guess at: the run says which one and sends nothing.
#[test]
fn a_module_without_a_destination_stops_the_run_and_names_it() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    mock.set_secret("apifox_token", "tok-1");
    // The project is answered, this module's own row is not.
    mock.add_file(
        PATH,
        "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\nmoved = \"KEEP\"\n",
    );
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"] }));
    assert_eq!(answer["sent"], json!([]));
    let missing = answer["missing"].as_array().expect("a list of what is owed");
    assert!(
        missing.iter().any(|one| one.as_str().unwrap_or_default().contains("「core」")),
        "the answer says which module has no row: {missing:?}"
    );
    assert!(
        missing.iter().any(|one| one.as_str().unwrap_or_default().contains(PATH)),
        "and the file to write it in: {missing:?}"
    );
    assert_eq!(sent(&mock), Vec::<String>::new(), "no destination, no request");
}

/// A path the source does not have stops the whole call: sending the half that matched would leave the
/// agent writing a checklist for an upload that never happened.
#[test]
fn a_path_that_is_not_in_the_source_answers_with_candidates_and_sends_nothing() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(
        &mock,
        "upload_apifox",
        json!({ "paths": ["POST /basic/operator/pageList", "post /basic/operator/pageListx"] }),
    );
    assert_eq!(answer["sent"], json!([]));
    assert_eq!(answer["unmatched"].as_array().expect("one entry per path that missed").len(), 1);
    let near = answer["unmatched"][0]["near"].as_array().expect("what it was close to");
    assert!(
        near.iter().any(|one| one.as_str().unwrap_or_default() == "POST /basic/operator/pageList"),
        "the path one letter away is offered back: {near:?}"
    );
    assert_eq!(sent(&mock), Vec::<String>::new());
    assert!(answer["hint"].as_str().unwrap_or_default().contains("一条都没发"));
}

/// The listing is what makes the first two rules workable: counted without a filter, written out with
/// one, and saying the same destination the file holds — without going to Apifox to check it.
#[test]
fn a_listing_names_the_paths_and_the_answers_that_are_still_owed() {
    let mock = ready(&[
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("api/src/main/java/com/shop/WalletController.java", LEAKING),
    ]);
    let broad = call(&mock, "list_endpoints", json!({}));
    assert_eq!(broad["counts"]["total"], json!(3));
    assert!(broad.get("endpoints").is_none(), "951 rows are not what a question about one controller needs");
    let owed = broad["missing"].as_array().expect("what an upload would still have to ask");
    assert_eq!(owed.len(), 1, "the file answers the rest, so only the module's own row is owed: {owed:?}");
    assert!(owed[0].as_str().unwrap_or_default().contains("「api」"), "and it names the module: {owed:?}");

    let found = call(&mock, "list_endpoints", json!({ "filter": "wallet" }));
    assert_eq!(found["counts"], json!({ "matched": 1, "total": 3 }));
    assert_eq!(
        found["endpoints"][0],
        json!({
            "method": "POST",
            "path": "/basic/wallet/charge",
            "module": "api",
            "handler": "com.shop.WalletController#charge",
            "file": "api/src/main/java/com/shop/WalletController.java",
            "line": 11,
        }),
        "a module no row answers for has no destination to claim: {found}"
    );
    assert_eq!(sent(&mock), Vec::<String>::new(), "reading the project asks nothing of the network");

    let placed = call(&mock, "list_endpoints", json!({ "filter": "pageList" }));
    assert_eq!(placed["endpoints"][0]["target"], json!({ "project": "1024", "folder": "后端", "models": "501" }));
}

/// A row naming a module places it; a row naming its parent only says which project the subtree is sent
/// to. The directory questions for the module below still go out, which an upload cannot ask in a call
/// from outside the window — so the listing owes it the same answer `missing` gives, instead of handing a
/// model a landing the run would stop for.
#[test]
fn a_module_under_a_parent_row_is_asked_for_its_own_directory() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    mock.set_secret("apifox_token", "tok-1");
    mock.add_file(
        PATH,
        "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\nmoved = \"KEEP\"\n\n\
         [[module]]\nmodule = \"common\"\nproject = \"2048\"\nfolder = \"公共\"\nschema-folder = \"501\"\n",
    );
    mock.add_file("common/common-all/src/main/java/com/shop/OperatorController.java", CONTROLLER);

    let found = call(&mock, "list_endpoints", json!({ "filter": "pageList" }));
    assert_eq!(found["endpoints"][0]["module"], json!("common/common-all"));
    assert!(
        found["endpoints"][0].get("target").is_none(),
        "the parent's 公共 is not this module's answer: {}",
        found["endpoints"][0]
    );
    let missing = found["missing"].as_array().expect("what an upload would still ask");
    assert!(
        missing.iter().any(|one| one.as_str().unwrap_or_default().contains("「common/common-all」")),
        "and it is named as owed: {missing:?}"
    );
    assert_eq!(sent(&mock), Vec::<String>::new());
}

/// A document that carries `{{secret:…}` is refused before it leaves, agent or not: the placeholder is
/// what the IDE fills with the account's real token on the way out.
#[test]
fn a_document_naming_a_secret_still_stops_a_headless_upload() {
    let mock = ready(&[("core/src/main/java/com/shop/WalletController.java", LEAKING)]);
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/wallet/charge"] }));
    let stopped = answer["stopped"].as_str().expect("the run says where it stopped: {answer}");
    assert!(stopped.contains("{{secret:"), "said: {stopped}");
    assert_eq!(answer["batches"].as_array().expect("the batch that never sent").len(), 1);
    assert_eq!(sent(&mock), Vec::<String>::new());
}
