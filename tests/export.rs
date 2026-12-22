//! The export as the user meets it: a right-click, one save dialog, a plain OpenAPI file in the
//! project. The export is fully offline — one test locks that, so a future helper reaching the
//! network through this command would fail here rather than on the marketplace page.

use code2api::Code2Api;
use openidea_plugin::Plugin;
use openidea_plugin::host;
use openidea_plugin::mock::MockHost;
use serde_json::Value;

const GRANTED: &[&str] = &["project.read", "project.write"];
const SCOPE: &str = "/home/dev/shop";

const CONTROLLER: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/operator\")\n\
     public class OperatorController {\n\
         /** 分页查询 */\n\
         @PostMapping(\"pageList\")\n\
         public String pageList(@RequestBody OperatorQuery query) { return null; }\n\
     }\n";

const QUERY: &str = "package com.shop;\n\
     public class OperatorQuery {\n\
         /** 名称 */\n\
         private String name;\n\
         public String getName() { return name; }\n\
         public void setName(String name) { this.name = name; }\n\
     }\n";

/// A scanned project with the plugin's two read/write capabilities and nothing else: no secrets,
/// no network grants — the export must not need either.
fn scanned(granted: &[&str]) -> MockHost {
    let mock = MockHost::install().with_capabilities(granted);
    mock.set_project_root(Some(SCOPE));
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    mock.add_file("core/src/main/java/com/shop/OperatorQuery.java", QUERY);
    mock
}

/// Runs the command and answers its save dialog with `picked`.
fn export(mock: &MockHost, picked: Option<&str>) {
    match picked {
        Some(path) => mock.answer_next_prompt(Some(&[path])),
        None => mock.answer_next_prompt(None),
    }
    Code2Api::default().run_command("export", &mock.invocation(), None).unwrap();
}

#[test]
fn a_scan_lands_in_the_project_as_plain_openapi() {
    let mock = scanned(GRANTED);
    export(&mock, Some(&format!("{SCOPE}/docs/openapi.json")));
    let text = host::project_of(SCOPE).unwrap().read_file("docs/openapi.json").unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["openapi"], "3.0.1");
    assert_eq!(doc["info"]["title"], "shop", "named after the project folder");
    assert_eq!(doc["paths"].as_object().unwrap().keys().collect::<Vec<_>>(), ["/basic/operator/pageList"]);
    assert!(doc["paths"]["/basic/operator/pageList"]["post"]["x-apifox-folder"].is_null());
    assert!(doc["components"]["schemas"]["OperatorQuery"]["properties"]["name"].is_object());
    assert!(!text.contains("x-apifox-folder"), "the export carries no Apifox tree");
    assert!(mock.requests().is_empty(), "not one request leaves the plugin");
    let said = mock.notifications();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].body, format!("已导出 {SCOPE}/docs/openapi.json：接口 1 个、数据模型 1 个。"));
}

#[test]
fn a_closed_dialog_writes_nothing() {
    let mock = scanned(GRANTED);
    export(&mock, None);
    assert_eq!(mock.notifications()[0].body, "已取消导出。");
    assert!(host::project_of(SCOPE).unwrap().read_file("openapi.json").is_err());
}

#[test]
fn a_path_outside_the_project_falls_back_to_its_root() {
    let mock = scanned(GRANTED);
    export(&mock, Some("/home/dev/elsewhere/api"));
    let text = host::project_of(SCOPE).unwrap().read_file("openapi.json").unwrap();
    assert!(text.contains("\"openapi\""));
    let said = &mock.notifications()[0].body;
    assert!(said.starts_with(&format!("已导出 {SCOPE}/openapi.json：")), "said: {said}");
    assert!(said.contains("选的位置不在工程里，已写到工程根目录。"), "said: {said}");
}

#[test]
fn a_project_that_may_not_be_written_says_so_instead_of_failing() {
    let mock = scanned(&["project.read"]);
    export(&mock, Some(&format!("{SCOPE}/openapi.json")));
    let said = &mock.notifications()[0].body;
    assert!(said.contains("没给 project.write 权限") && said.contains("没写出"), "said: {said}");
}

#[test]
fn a_range_without_handlers_says_so_before_any_dialog() {
    let mock = MockHost::install().with_capabilities(GRANTED);
    mock.set_project_root(Some(SCOPE));
    mock.add_file("core/src/main/java/com/shop/Order.java", "package com.shop;\npublic class Order {}\n");
    let file = format!("{SCOPE}/core/src/main/java/com/shop/Order.java");
    mock.select_paths(&[file.as_str()]);
    Code2Api::default().run_command("export", &mock.invocation(), None).unwrap();
    assert_eq!(mock.notifications()[0].body, "这个范围内没有扫描到接口。");
}
