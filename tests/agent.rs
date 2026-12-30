//! The agent's end, driven the way an MCP call reaches it: no window to ask in, nobody to answer, and
//! the mock host saying what actually left the machine. What a person answers in a dialog, a model has to
//! have written in `.openidea/code2api.toml` — so the first half is about what happens when it is, and
//! when it is not. The second half is about who decides the batch: the agent's own paths, the project's
//! git, or the two agreeing, and the answer that has to carry the evidence because no dialog shows it.
//! The last is about the two things a call from outside the window cannot decide for itself: which
//! Apifox project a person agreed to write into, and which batch was shown to anyone before it left.

use code2api::Code2Api;
use code2api::mapping::PATH;
use openidea_plugin::CommitInfo;
use openidea_plugin::HttpResponse;
use openidea_plugin::McpProvider;
use openidea_plugin::host;
use openidea_plugin::mock::MockHost;
use serde_json::{Value, json};

const SCOPE: &str = "/home/dev/shop";
const GRANTED: &[&str] = &["project.read", "project.write", "storage", "secrets", "vcs.read", "net:api.apifox.com"];
/// The address an upload writes to when the settings name no private deployment.
const SAAS: &str = "https://api.apifox.com";
/// Where this folder's confirmations hang while it belongs to no repository: the fallback the record
/// uses when there is no remote to tie a checkout to.
const TRUSTED: &str = "trust-dir-/home/dev/shop";

/// The projects one token reaches, so a destination written in words can be read as a number.
const LIST: &str = r#"{"data":[
  {"id":1024,"name":"宠物店ERP","team":{"id":1,"name":"默认团队"}},
  {"id":"2048","name":"演示项目","description":"sample"}
]}"#;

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

/// A second controller in the same module, so a circle that picks one file has an answer that is
/// visibly about that file rather than about everything nearby.
const CHANGED: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/wallet\")\n\
     public class WalletController {\n\
         @GetMapping(\"health\")\n\
         public String health() { return null; }\n\
     }\n";

/// Every question an upload asks, answered by the project's own file: the state a first manual upload
/// leaves behind, which is what an agent drives from.
const ANSWERED: &str = "project = \"1024\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\n\
                        moved = \"KEEP\"\n\n[[module]]\nmodule = \"core\"\nfolder = \"后端\"\n\
                        schema-folder = \"501\"\n";

/// A host with the project open, the token filled, the answers in its file, and the destination those
/// answers name agreed to on this machine: the state a first manual upload leaves behind.
fn ready(files: &[(&str, &str)]) -> MockHost {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    let token = code2api::apifox::server_secret_name(SAAS).unwrap();
    mock.set_secret(&token, "tok-1");
    mock.add_file(PATH, ANSWERED);
    host::storage::set(TRUSTED, &format!("{SAAS}|1024")).unwrap();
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

/// The last commit, which is what a file's own time is measured against.
fn commit(when: i64) -> CommitInfo {
    CommitInfo {
        id: "abcdef".into(),
        short_id: "abc".into(),
        author: "blutter".into(),
        author_email: "blutter@example.com".into(),
        date: when,
        subject: "前一版".into(),
        body: String::new(),
        parents: vec![],
    }
}

fn call(mock: &MockHost, tool: &str, args: Value) -> Value {
    asked(mock, tool, args, &mut Code2Api::default())
}

/// One plugin instance carrying both calls, which is how the IDE holds it between the two tools: what an
/// upload may send is the batch the listing last wrote out, and that memory lives on the instance.
fn asked(mock: &MockHost, tool: &str, args: Value, plugin: &mut Code2Api) -> Value {
    let said = plugin.call(tool, &args.to_string(), &mock.invocation()).expect("the tool answered");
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
    let token = code2api::apifox::server_secret_name(SAAS).unwrap();
    mock.set_secret(&token, "tok-1");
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
    assert_eq!(
        placed["endpoints"][0]["target"],
        json!({ "project": "1024", "folder": "后端", "models": "501", "confirmed": true }),
        "the row says whether anyone agreed to the project it points at"
    );
}

/// A row naming a module places it; a row naming its parent only says which project the subtree is sent
/// to. The directory questions for the module below still go out, which an upload cannot ask in a call
/// from outside the window — so the listing owes it the same answer `missing` gives, instead of handing a
/// model a landing the run would stop for.
#[test]
fn a_module_under_a_parent_row_is_asked_for_its_own_directory() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    let token = code2api::apifox::server_secret_name(SAAS).unwrap();
    mock.set_secret(&token, "tok-1");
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

/// A file the agent wrote ten minutes ago is invisible to git until someone stages it, which is exactly
/// why naming the file works: the paths come out of the source, and the agent never has to remember one.
#[test]
fn a_named_file_uploads_the_interfaces_the_source_says_it_holds() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.on_fetch(move |_| Ok(imported()));
    let mut plugin = Code2Api::default();

    let files = json!({ "files": ["/home/dev/shop/core/src/main/java/com/shop/OperatorController.java"] });
    asked(&mock, "list_endpoints", files.clone(), &mut plugin);
    let answer = asked(&mock, "upload_apifox", files, &mut plugin);
    assert_eq!(
        answer["sent"],
        json!([
            { "method": "POST", "path": "/basic/operator/pageList", "module": "core", "why": "你点名的文件" },
            { "method": "GET", "path": "/basic/operator/list", "module": "core", "why": "你点名的文件" },
        ]),
        "an absolute path is the same file, and both of its handlers came from the source: {answer}"
    );
    assert_eq!(answer["circle"]["files"]["named"], json!(1));
    assert_eq!(answer["circle"]["endpoints"], json!(2));
    assert_eq!(sent(&mock).len(), 1, "one module, one import");
}

/// Where the repository can answer, it outranks the agent's own claim: `changed` selects whatever is
/// uncommitted against HEAD, and says which source placed each row.
#[test]
fn an_uncommitted_patch_names_the_paths_the_agent_does_not_have_to_remember() {
    let mock = ready(&[
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("core/src/main/java/com/shop/WalletController.java", CHANGED),
    ]);
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/OperatorController.java",
        vec![],
        Some(
            "diff --git a/core/src/main/java/com/shop/WalletController.java b/core/src/main/java/com/shop/WalletController.java\n\
             --- a/core/src/main/java/com/shop/WalletController.java\n\
             +++ b/core/src/main/java/com/shop/WalletController.java\n\
             @@ -1,3 +1,3 @@\n"
                .to_string(),
        ),
    );
    mock.on_fetch(move |_| Ok(imported()));

    let mut plugin = Code2Api::default();
    let round = json!({ "changed": true });
    asked(&mock, "list_endpoints", round.clone(), &mut plugin);
    let answer = asked(&mock, "upload_apifox", round, &mut plugin);
    assert_eq!(
        answer["sent"],
        json!([{ "method": "GET", "path": "/basic/wallet/health", "module": "core", "why": "git 未提交" }]),
        "the file git did not name stays home: {answer}"
    );
    assert_eq!(answer["circle"]["files"], json!({ "git": 1, "recent": 0, "named": 0 }));
    assert_eq!(answer["circle"]["said"], json!(null), "nothing about the repository went unread");
}

/// A project git cannot speak for has no evidence to circle on, and an empty answer would read as "this
/// round changed nothing". It stops, and says why.
#[test]
fn a_project_outside_git_stops_a_circle_rather_than_ansering_nothing() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "changed": true }));
    assert_eq!(answer["sent"], json!([]));
    assert_eq!(sent(&mock), Vec::<String>::new());
    let said = answer["circle"]["said"].as_str().expect("the gap in the evidence is named: {answer}");
    assert!(said.contains("不在 git 下"), "said: {said}");
}

/// A file with no interface in it is a normal thing to have edited — a DTO, a service — so it is said
/// rather than scolded. A name the project does not have at all is said too, and neither one is sent.
#[test]
fn a_named_file_with_no_interface_in_it_is_said_and_not_guessed_at() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.add_file("core/src/main/java/com/shop/OrderVO.java", "package com.shop;\npublic class OrderVO {}\n");
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(
        &mock,
        "upload_apifox",
        json!({ "files": ["core/src/main/java/com/shop/OrderVO.java", "core/src/main/java/com/shop/Gone.java"] }),
    );
    assert_eq!(answer["sent"], json!([]), "nothing in those files is an interface");
    assert_eq!(answer["silent"], json!(["core/src/main/java/com/shop/OrderVO.java"]));
    assert_eq!(answer["unknown"], json!(["core/src/main/java/com/shop/Gone.java"]));
    assert_eq!(sent(&mock), Vec::<String>::new());
}

/// Naming paths as well as the round asks both accounts to agree: an interface the source has but this
/// round never touched is not what the call meant to send.
#[test]
fn paths_and_a_circle_have_to_name_the_same_interface() {
    let mock = ready(&[
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("core/src/main/java/com/shop/WalletController.java", CHANGED),
    ]);
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/WalletController.java",
        vec![],
        Some("+++ b/core/src/main/java/com/shop/WalletController.java\n".to_string()),
    );
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"], "changed": true }));
    assert_eq!(answer["sent"], json!([]));
    assert!(answer["hint"].as_str().unwrap_or_default().contains("没有交集"), "said: {answer}");
    assert_eq!(answer["circle"]["endpoints"], json!(1), "the circle saw the one it had: {answer}");
    assert_eq!(sent(&mock), Vec::<String>::new());

    let mut plugin = Code2Api::default();
    let both = json!({ "paths": ["GET /basic/wallet/health"], "changed": true });
    asked(&mock, "list_endpoints", json!({ "changed": true }), &mut plugin);
    let agreed = asked(&mock, "upload_apifox", both, &mut plugin);
    assert_eq!(agreed["sent"].as_array().expect("both agree on this one").len(), 1);
}

/// A branch left open for two days has forty uncommitted files, which is not one round. Past the
/// ceiling the call asks for names instead of sending what it found.
#[test]
fn a_circle_wider_than_one_round_is_sent_back_to_naming_paths() {
    let mock = ready(&[]);
    for index in 0..61 {
        mock.add_file(
            &format!("core/src/main/java/com/shop/C{index}.java"),
            &format!(
                "package com.shop;\nimport org.springframework.web.bind.annotation.*;\n@RestController\n\
                 @RequestMapping(\"/c{index}\")\npublic class C{index} {{ @GetMapping(\"x\") public String x() {{ return null; }} }}\n"
            ),
        );
    }
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/C0.java",
        vec![],
        Some((0..61).map(|index| format!("+++ b/core/src/main/java/com/shop/C{index}.java\n")).collect::<String>()),
    );
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "changed": true }));
    assert_eq!(answer["sent"], json!([]));
    assert_eq!(answer["circle"]["endpoints"], json!(61));
    assert!(answer["hint"].as_str().unwrap_or_default().contains("超过一次能自动传的"), "said: {answer}");
    assert_eq!(sent(&mock), Vec::<String>::new(), "the ceiling is checked before a byte goes out");
}

/// A switch written as a word is a mistake to say back, not a no to read: `changed: "yes"` means the
/// caller wanted a circle, and answering 一条都没发 would teach it that it did not.
#[test]
fn a_switch_written_as_a_word_is_answered_as_a_mistake() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    let said =
        Code2Api::default().call("upload_apifox", json!({ "changed": "yes" }).to_string().as_str(), &mock.invocation());
    let error = said.expect_err("a boolean is a boolean: {said}");
    assert!(error.to_string().contains("要写成 true 或 false"), "said: {error}");
}

/// The listing narrows the same way the upload does, from the same evidence: an agent can read what a
/// `changed` call would send before it lets one go.
#[test]
fn a_listing_can_ask_the_project_what_this_round_touched() {
    let mock = ready(&[
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("core/src/main/java/com/shop/WalletController.java", CHANGED),
    ]);
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/OperatorController.java",
        vec![],
        Some("+++ b/core/src/main/java/com/shop/WalletController.java\n".to_string()),
    );

    let answer = call(&mock, "list_endpoints", json!({ "changed": true }));
    let rows = answer["endpoints"].as_array().expect("the round's own rows: {answer}");
    assert_eq!(rows.len(), 1, "the file git named, and only it: {answer}");
    assert_eq!(rows[0]["path"], json!("/basic/wallet/health"));
    assert_eq!(rows[0]["file"], json!("core/src/main/java/com/shop/WalletController.java"));
    assert_eq!(rows[0]["why"], json!("git 未提交"), "the row says which source placed it");
    assert_eq!(answer["counts"], json!({ "matched": 1, "total": 3 }));
    assert_eq!(answer["circle"]["files"], json!({ "git": 1, "recent": 0, "named": 0 }));
    assert_eq!(sent(&mock), Vec::<String>::new(), "reading stays reading");
}

/// The answer file may name any project the token reaches, which is why naming one is not an order to
/// write into it. A destination nobody agreed to on this machine stops the call, and the answer says where
/// to agree instead of sending the document to find out.
#[test]
fn a_destination_nobody_agreed_to_stops_an_upload_that_cannot_ask() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    host::storage::set(TRUSTED, &format!("{SAAS}|2048")).unwrap();
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"] }));
    assert_eq!(answer["sent"], json!([]), "a project the file started naming is not a place to send: {answer}");
    let missing = answer["missing"].as_array().expect("what the call is owed: {answer}");
    assert!(
        missing.iter().any(|one| one.as_str().unwrap_or_default().contains("没人确认过")),
        "and it says so: {missing:?}"
    );
    assert_eq!(sent(&mock), Vec::<String>::new(), "nothing left the machine on an agreement nobody gave");
}

/// A destination written in words resolves only while the run reads it, so the refusal belongs there too:
/// the listing cannot say whether 宠物店ERP is a project anyone agreed to, and the upload finds out and
/// stops before the first byte of the import goes out.
#[test]
fn a_project_named_in_words_is_refused_once_the_run_knows_its_number() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    let token = code2api::apifox::server_secret_name(SAAS).unwrap();
    mock.set_secret(&token, "tok-1");
    mock.add_file(
        PATH,
        "project = \"宠物店ERP\"\noverwrite = \"AUTO_MERGE\"\nschema-overwrite = \"AUTO_MERGE\"\nmoved = \"KEEP\"\n\n\
         [[module]]\nmodule = \"core\"\nfolder = \"后端\"\nschema-folder = \"501\"\n",
    );
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    host::storage::set(TRUSTED, &format!("{SAAS}|2048")).unwrap();
    let list = HttpResponse { status: 200, headers: vec![], body: LIST.as_bytes().to_vec() };
    mock.on_fetch(move |request| match request.url.contains("user-projects") {
        true => Ok(list.clone()),
        false => Ok(imported()),
    });

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"] }));
    let stopped = answer["stopped"].as_str().expect("the run says where it stopped: {answer}");
    assert!(stopped.contains("1024"), "the project it would have written is named: {stopped}");
    assert!(stopped.contains("确认过"), "and why it did not: {stopped}");
    assert_eq!(sent(&mock), Vec::<String>::new());
}

/// The confirmation follows the repository rather than the folder, which is what makes it hold for the
/// second clone of a remote this machine already sent to.
#[test]
fn a_confirmation_carries_to_another_checkout_of_the_same_repository() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some("/home/dev/second-shop"));
    let token = code2api::apifox::server_secret_name(SAAS).unwrap();
    mock.set_secret(&token, "tok-1");
    mock.set_vcs_remotes(&[("origin", "git@github.com:acme/erp.git")]);
    mock.add_file(PATH, ANSWERED);
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    host::storage::set("trust-github.com/acme/erp", &format!("{SAAS}|1024")).unwrap();
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"] }));
    assert_eq!(answer["sent"].as_array().expect("the checkout of an answered repository sends: {answer}").len(), 1);
    assert_eq!(sent(&mock).len(), 1);
}

/// A round the repository picked is a batch nobody typed, and the host's confirmation for the tool names
/// the tool rather than the interfaces: so the batch has to have been written out for a person to read,
/// and an upload with no listing behind it answers with what it would have sent instead of sending it.
#[test]
fn a_circled_round_waits_to_be_written_out_as_a_list_first() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/OperatorController.java",
        vec![],
        Some("+++ b/core/src/main/java/com/shop/OperatorController.java\n".to_string()),
    );
    mock.on_fetch(move |_| Ok(imported()));
    let mut plugin = Code2Api::default();

    let blind = asked(&mock, "upload_apifox", json!({ "changed": true }), &mut plugin);
    assert_eq!(blind["sent"], json!([]), "nothing was shown, so nothing went out: {blind}");
    assert!(blind["hint"].as_str().unwrap_or_default().contains("list_endpoints"), "said: {blind}");
    assert_eq!(sent(&mock), Vec::<String>::new());

    let shown = asked(&mock, "list_endpoints", json!({ "changed": true }), &mut plugin);
    let rows = shown["endpoints"].as_array().expect("the round's own rows: {shown}");
    assert_eq!(rows.len(), 2, "the file git named holds two handlers: {shown}");
    let answer = asked(&mock, "upload_apifox", json!({ "changed": true }), &mut plugin);
    assert_eq!(answer["sent"].as_array().expect("what was shown is what goes: {answer}").len(), 2);
    assert_eq!(sent(&mock).len(), 1);
}

/// A showing covers the batch as the answers stood when it was written out. Move one of them and the list
/// a person read is a different batch, so the upload says so rather than sending the new one.
#[test]
fn an_answer_moved_after_the_showing_is_not_the_batch_that_was_shown() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.set_vcs_reads(
        vec![commit(1_700_000_000)],
        "core/src/main/java/com/shop/OperatorController.java",
        vec![],
        Some("+++ b/core/src/main/java/com/shop/OperatorController.java\n".to_string()),
    );
    mock.on_fetch(move |_| Ok(imported()));
    let mut plugin = Code2Api::default();

    asked(&mock, "list_endpoints", json!({ "changed": true }), &mut plugin);
    mock.add_file(PATH, &format!("{ANSWERED}branch = \"feature/reconcile\"\n"));

    let moved = asked(&mock, "upload_apifox", json!({ "changed": true }), &mut plugin);
    assert_eq!(moved["sent"], json!([]), "the file no longer says what the listing said: {moved}");
    assert_eq!(sent(&mock), Vec::<String>::new());

    asked(&mock, "list_endpoints", json!({ "changed": true }), &mut plugin);
    let answer = asked(&mock, "upload_apifox", json!({ "changed": true }), &mut plugin);
    assert_eq!(answer["sent"].as_array().expect("shown again, sent now: {answer}").len(), 2);
}

/// A batch the caller wrote out itself needs no showing: the paths are in the arguments, where whoever
/// approves the call reads them.
#[test]
fn named_paths_are_their_own_showing() {
    let mock = ready(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    mock.on_fetch(move |_| Ok(imported()));

    let answer = call(&mock, "upload_apifox", json!({ "paths": ["POST /basic/operator/pageList"] }));
    assert_eq!(answer["sent"].as_array().expect("a named path needs no listing first: {answer}").len(), 1);
    assert_eq!(sent(&mock).len(), 1);
}
