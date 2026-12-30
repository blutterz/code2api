//! The host end of the scan: what the Endpoints panel gets, and what the `scan` command says,
//! driven through the mock host the same way the IDE drives the real one.

use code2api::Code2Api;
use openidea_plugin::HttpResponse;
use openidea_plugin::Plugin;
use openidea_plugin::endpoints::EndpointsProvider;
use openidea_plugin::host;
use openidea_plugin::mock::MockHost;
use serde_json::{Value, json};

const CONTROLLER: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/operator\")\n\
     public class OperatorController {\n\
         @PostMapping(\"pageList\")\n\
         public String pageList() { return null; }\n\
         /**\n\
          * 物理删除\n\
          * @ignore 内部接口\n\
          */\n\
         @DeleteMapping(\"delete\")\n\
         public String delete() { return null; }\n\
     }\n";

/// A row as the panel gets it: verb, path, handler, and the declaration it points at.
type Row = (Option<String>, String, String, (String, u32));

fn panel(files: &[(&str, &str)]) -> Vec<Row> {
    let mock = MockHost::install();
    for (path, text) in files {
        mock.add_file(path, text);
    }
    let mut plugin = Code2Api::default();
    plugin
        .endpoints(&mock.invocation())
        .unwrap()
        .into_iter()
        .map(|e| (e.method, e.path, e.handler.unwrap_or_default(), (e.location.path, e.location.range.start.line)))
        .collect()
}

#[test]
fn a_controller_answers_on_the_panel_and_the_command_says_so() {
    let rows = panel(&[("core/src/main/java/com/shop/OperatorController.java", CONTROLLER)]);
    assert_eq!(
        rows,
        vec![(
            Some("POST".to_string()),
            "/basic/operator/pageList".to_string(),
            "com.shop.OperatorController#pageList".to_string(),
            ("/project/core/src/main/java/com/shop/OperatorController.java".to_string(), 6),
        )],
        "the handler line travels with the route, in the host's own spelling of the path"
    );

    let mock = MockHost::install();
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    let mut plugin = Code2Api::default();
    // The host hands a command's return value to nobody, so the summary has to travel as a balloon.
    assert_eq!(plugin.run_command("scan", &mock.invocation(), None).unwrap(), None);
    let said = mock.notifications();
    assert_eq!(said.len(), 1, "one balloon per run");
    assert_eq!(said[0].title, "code2api");
    assert!(said[0].body.starts_with("1 个接口，来自 1 个控制器"), "said: {:?}", said[0].body);
    assert!(plugin.run_command("nope", &mock.invocation(), None).is_err());
}

/// The panel files a row under this word, and the IDE's own scan files the same route under the bare
/// `Spring` — two rows nobody can tell apart. Naming who read it is what makes the filter usable.
#[test]
fn a_panel_row_says_which_plugin_read_it() {
    let mock = MockHost::install();
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    mock.add_file(
        "core/src/main/java/com/shop/CouponResource.java",
        "package com.shop;\n\
         import jakarta.ws.rs.GET;\n\
         import jakarta.ws.rs.Path;\n\
         @Path(\"/coupons\")\n\
         public class CouponResource {\n\
         \x20   @GET\n\x20   public String list() { return \"[]\"; }\n\
         }\n",
    );
    let found = Code2Api::default().endpoints(&mock.invocation()).unwrap();
    let mut read = found.into_iter().map(|e| e.framework).collect::<Vec<_>>();
    read.sort();
    assert_eq!(read, ["code2api · JAX-RS", "code2api · Spring"], "one label per family, both ours");
}

#[test]
fn the_rules_and_the_module_config_reach_the_panel() {
    let rows = panel(&[
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("core/src/main/resources/application.yml", "server:\n  servlet:\n    context-path: /api\n"),
        ("core/src/main/resources/.code2api.properties", "class.prefix.path=${server.servlet.context-path}\n"),
        ("core/.apifox-helper.properties", "ignore.path = /basic/operator/pageList\n"),
    ]);
    assert_eq!(rows, Vec::new(), "a rule naming the path drops it, however the prefix got there");
}

#[test]
fn a_route_the_host_would_reject_is_left_out_rather_than_looking_wrong() {
    // One space in one path makes the whole batch invalid to the host, so the row must not ship.
    let rows = panel(&[(
        "m/src/main/java/com/x/SpotController.java",
        "package com.x;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         public class SpotController {\n\
             @GetMapping(\"/fine\") public String fine() { return null; }\n\
             @GetMapping(\"/has space\") public String space() { return null; }\n\
         }\n",
    )]);
    assert_eq!(
        rows.iter().map(|(_, path, _, _)| path.clone()).collect::<Vec<_>>(),
        vec!["/fine".to_string()],
        "the readable route still reaches the panel"
    );
}

#[test]
fn a_project_without_containers_lists_nothing() {
    let rows = panel(&[("core/src/main/java/com/shop/Order.java", "package com.shop;\npublic class Order {}\n")]);
    assert_eq!(rows, Vec::new());
}

/// The reason a big project's panel stayed empty: the host funds a long call only once that call has
/// said it is long, and a read that waits until it is tired says it too late. So the promise is made
/// before the first file, from the list the host already handed over.
#[test]
fn a_wide_read_promises_a_task_before_it_reads() {
    let mock = MockHost::install();
    for at in 0..code2api::resolve::Index::WATCH {
        mock.add_file(&format!("core/src/main/java/com/shop/C{at:03}.java"), CONTROLLER);
    }
    let rows = Code2Api::default().endpoints(&mock.invocation()).unwrap();
    assert_eq!(rows.len(), code2api::resolve::Index::WATCH, "every controller still answered");
    let tasks = mock.tasks();
    assert_eq!(tasks.len(), 1, "one task per read");
    assert_eq!(tasks[0].title, "code2api: 读取这个工程的接口");
    let last = tasks[0].reports.last().expect("progress reported");
    assert_eq!(last.0, code2api::resolve::Index::WATCH as u32, "and it says how far the read got");
    // A bar with no total never looks finished, which from the status bar is indistinguishable from a
    // read that stopped. The row also has to close: the host keeps it open until the handle is dropped.
    assert_eq!(last.1, Some(code2api::resolve::Index::WATCH as u32), "the bar knows how far it has to go");
    assert!(tasks[0].ended, "the row is closed when the read is over");
}

/// A scan crosses [`Index::READ_BATCH`] in more than one host read and still answers every file.
#[test]
fn a_scan_reads_more_files_than_one_batch_and_answers_all_of_them() {
    let mock = MockHost::install();
    let count = code2api::resolve::Index::READ_BATCH + 2;
    for at in 0..count {
        mock.add_file(
            &format!("core/src/main/java/com/shop/C{at:03}.java"),
            &format!(
                "package com.shop;\n\
                 import org.springframework.web.bind.annotation.*;\n\
                 @RestController\n\
                 public class C{at:03} {{\n\
                     @GetMapping(\"/c{at}\") public String get() {{ return null; }}\n\
                 }}\n"
            ),
        );
    }
    let rows = Code2Api::default().endpoints(&mock.invocation()).unwrap();
    assert_eq!(rows.len(), count, "every controller in every batch reached the panel");
    let tasks = mock.tasks();
    assert_eq!(tasks.len(), 1, "one task per read");
    let last = tasks[0].reports.last().expect("progress reported");
    assert_eq!(last.1, Some(count as u32), "the bar spans every batch");
}

/// A project that fits one bare call does not announce itself: a task row that lives for 300 ms, on
/// every refresh, is noise where the scan was never going to need the host's help.
#[test]
fn a_read_that_fits_its_budget_says_nothing_about_a_task() {
    let mock = MockHost::install();
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    assert_eq!(Code2Api::default().endpoints(&mock.invocation()).unwrap().len(), 1);
    assert!(mock.tasks().is_empty(), "a small project is a call, not a task");
}

#[test]
fn an_unsaved_edit_shows_on_the_panel_as_the_host_reads_open_editors_first() {
    let mock = MockHost::install();
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    let edited = CONTROLLER.replace("pageList", "listAll");
    mock.open_editor("/project/core/src/main/java/com/shop/OperatorController.java", "java", &edited, &[]);
    let rows = Code2Api::default()
        .endpoints(&mock.invocation())
        .unwrap()
        .into_iter()
        .map(|e| e.handler.unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(rows, ["com.shop.OperatorController#listAll"], "the buffer wins over the file on disk");
}

const SUPPLIER: &str = "package com.shop;\n\
     import org.springframework.web.bind.annotation.*;\n\
     @RestController\n\
     @RequestMapping(\"/basic/supplier\")\n\
     public class SupplierController {\n\
         @PostMapping(\"add\") public String add() { return null; }\n\
     }\n";

const RESOURCE: &str = "package com.shop;\n\
     import jakarta.ws.rs.*;\n\
     @Path(\"/orders\")\n\
     public class OrderResource {\n\
         @GET public String list() { return null; }\n\
     }\n";

/// The panel as the settings page leaves it. `settings` are raw JSON answers, keyed as the page keys them.
fn listed(files: &[(&str, &str)], settings: &[(&str, &str)]) -> Vec<String> {
    let mock = MockHost::install();
    for (key, value) in settings {
        mock.set_setting(key, value);
    }
    for (path, text) in files {
        mock.add_file(path, text);
    }
    Code2Api::default().endpoints(&mock.invocation()).unwrap().into_iter().map(|e| e.path).collect()
}

/// What the 代码识别 page says is what the scan reads: no switch is decorative.
#[test]
fn the_recognition_page_holds_the_last_word() {
    let both = [
        ("core/src/main/java/com/shop/OperatorController.java", CONTROLLER),
        ("core/src/main/java/com/shop/OrderResource.java", RESOURCE),
    ];
    assert_eq!(listed(&both, &[]), ["/basic/operator/pageList", "/orders"], "everything on by default");
    assert_eq!(
        listed(&both, &[("jaxrs", "false")]),
        ["/basic/operator/pageList"],
        "a framework off leaves its routes out, the other one's in"
    );
    assert_eq!(
        listed(&both, &[("rules", "\"ignore.path = /basic/operator/**\"")]),
        ["/orders"],
        "the rules box reads like one more properties file"
    );
}

/// The depth is the one answer the page gives that travels all the way into the document.
#[test]
fn a_shallower_depth_stops_the_reader_that_writes_the_document() {
    let deep = "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         import java.util.List;\n\
         @RestController\n\
         public class TreeController {\n\
             @GetMapping(\"/tree\") public List<List<List<List<String>>>> tree() { return null; }\n\
         }\n";
    let written = |depth: Option<&str>| {
        let mock = MockHost::install().with_capabilities(&["project.read", "project.write"]);
        mock.set_project_root(Some("/home/dev/shop"));
        mock.add_file("core/src/main/java/com/shop/TreeController.java", deep);
        if let Some(d) = depth {
            mock.set_setting("max_deep", d);
        }
        mock.answer_next_prompt(Some(&["/home/dev/shop/docs/openapi.json"]));
        Code2Api::default().run_command("export", &mock.invocation(), None).unwrap();
        host::project_of("/home/dev/shop").unwrap().read_file("docs/openapi.json").unwrap()
    };
    let given = written(Some("3"));
    assert!(given.contains("类型链超过 3 层"), "{given}");
    let default = written(None);
    assert!(!default.contains("类型链超过"), "{default}");
    assert!(default.contains("\"items\""), "ten layers are enough to unfold four of them");
}

/// The success counters of an import answer, in the shape Apifox sends them.
const IMPORTED: &str =
    r#"{"data":{"counters":{"endpointCreated":1,"endpointUpdated":0,"endpointIgnored":0,"endpointFailed":0}}}"#;

#[test]
fn a_selected_controller_narrows_the_upload_and_a_package_widens_it_again() {
    let mock = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "storage",
        "secrets",
        "net:api.apifox.com",
    ]);
    mock.add_file("core/src/main/java/com/shop/OperatorController.java", CONTROLLER);
    mock.add_file("core/src/main/java/com/shop/SupplierController.java", SUPPLIER);
    let token = code2api::apifox::server_secret_name("https://api.apifox.com").unwrap();
    mock.set_secret(&token, "tok-1");
    mock.select_paths(&["/project/core/src/main/java/com/shop/SupplierController.java"]);
    mock.answer_next_prompt(Some(&["1024"]));
    mock.answer_next_prompt(Some(&["KEEP_EXISTING"]));
    mock.answer_next_prompt(Some(&["KEEP_EXISTING"]));
    mock.answer_next_prompt(Some(&["go"]));
    let body = IMPORTED.to_string();
    mock.on_fetch(move |_| Ok(HttpResponse { status: 200, headers: vec![], body: body.clone().into_bytes() }));

    let mut plugin = Code2Api::default();
    plugin.run_command("upload", &mock.invocation(), None).unwrap();
    let uploaded = |n: usize| {
        let mut sent: Vec<_> = mock.requests().into_iter().filter(|r| r.url.contains("import-openapi")).collect();
        let sent = sent.remove(n);
        let envelope: Value = serde_json::from_slice(sent.body.as_ref().unwrap()).unwrap();
        let doc: Value = serde_json::from_str(envelope["input"].as_str().unwrap()).unwrap();
        assert_eq!(doc["info"]["title"], json!("project"), "named after the project folder");
        assert_eq!(
            envelope["options"]["endpointOverwriteBehavior"],
            json!("KEEP_EXISTING"),
            "the remembered answer is the one sent"
        );
        doc["paths"].as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(uploaded(0), ["/basic/supplier/add"], "only the selected controller's route travels");
    assert_eq!(mock.notifications()[0].body, "接口 新增 1、更新 0、跳过 0");

    // A package covers every controller under it; the remembered answers mean only the go-ahead is asked.
    mock.select_paths(&["/project/core/src/main/java/com/shop"]);
    mock.answer_next_prompt(Some(&["go"]));
    let mut plugin = Code2Api::default();
    plugin.run_command("upload", &mock.invocation(), None).unwrap();
    assert_eq!(uploaded(1), ["/basic/operator/pageList", "/basic/supplier/add"]);
}
