//! The document written to a file instead of sent: no token, no network, no questions.
//!
//! The export is the same document an upload would build — routes, expanded models, the scan's own
//! notes about what it could not read — minus the Apifox-only folder keys. It answers a save dialog,
//! writes through the project (the only file a command here writes by request), and reports what is
//! in the file. Nothing under `lang`, `resolve`, `route`, `schema` or `openapi` reaches the host;
//! this is that far end for the export, as `state` is for the scan and `apifox` is for the upload.

use crate::openapi::strip_apifox;
use crate::route::Route;
use crate::state::{Host, Report};
use openidea_plugin::{Error, FileDialog, FileFilter, host};
use serde_json::Value;

/// Exports `routes` as one OpenAPI 3 document. Answers the line the command reports.
pub fn run(host_: &Host, report: &mut Report, routes: &[Route], title: &str) -> Result<String, Error> {
    if routes.is_empty() {
        return Ok("这个范围内没有扫描到接口。".to_string());
    }
    let dialog = FileDialog {
        save: true,
        name: Some("openapi.json".to_string()),
        filters: vec![FileFilter { name: "OpenAPI JSON".to_string(), extensions: vec!["json".to_string()] }],
    };
    let Some(picked) = host::pick_file("导出 OpenAPI 文档", &dialog)? else {
        return Ok("已取消导出。".to_string());
    };
    let mut built = report.document(routes, title, "", "");
    strip_apifox(&mut built.doc);
    let text = serde_json::to_string_pretty(&built.doc)
        .map_err(|error| Error::Failed(format!("文档写不成 JSON：{error}")))?
        + "\n";
    let (target, moved) = host_.destination(&picked);
    if let Err(error) = host_.write(&target, &text) {
        if matches!(error, Error::Denied(_)) || error.to_string().contains("权限") {
            return Ok(format!("导出要往工程里写文件：没给 project.write 权限，{target} 没写出。"));
        }
        return Err(Error::Failed(format!("写 {target} 失败：{error}")));
    }
    let ops = built
        .doc
        .get("paths")
        .and_then(Value::as_object)
        .map(|items| items.values().filter_map(Value::as_object).map(|item| item.len()).sum())
        .unwrap_or(0);
    let models = built
        .doc
        .get("components")
        .and_then(|c| c.get("schemas"))
        .and_then(Value::as_object)
        .map_or(0, |schemas| schemas.len());
    let mut line = format!("已导出 {target}：接口 {ops} 个、数据模型 {models} 个。");
    if moved {
        line.push_str("选的位置不在工程里，已写到工程根目录。");
    }
    if !built.skipped.is_empty() {
        line.push_str(&format!("{} 个路径含未解析的占位符，没进文档。", built.skipped.len()));
    }
    if !built.notes.is_empty() {
        line.push_str(&format!("{} 个类型读不到源码，字段留空。", built.notes.len()));
    }
    Ok(line)
}
