//! Routes over a realistic tree: literal paths without a leading slash, a path written as an
//! interface constant, a custom mapping annotation, the ignore rules in both spellings, and the
//! module prefix from `application.yml` — the shapes `eairp`'s controllers actually use.

use code2api::config::Prefs;
use code2api::resolve::{Config, Index, MemorySources};
use code2api::route::{Route, Source, scan};
use serde_json::json;

fn shop() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "common/src/main/java/com/shop/api/ApiPaths.java",
        "package com.shop.api;\n\
         public interface ApiPaths { String V1 = \"/v1\"; String OPERATOR = \"/basic/operator\" + V1; }\n",
    );
    src.add(
        "common/src/main/java/com/shop/api/PostPage.java",
        "package com.shop.api;\n\
         import org.springframework.web.bind.annotation.PostMapping;\n\
         import java.lang.annotation.*;\n\
         @Target(ElementType.METHOD)\n\
         @Retention(RetentionPolicy.RUNTIME)\n\
         @PostMapping\n\
         public @interface PostPage { String[] value() default {}; }\n",
    );
    src.add(
        "core/src/main/java/com/shop/OperatorController.java",
        "package com.shop;\n\
         import com.shop.api.ApiPaths;\n\
         import com.shop.api.PostPage;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(ApiPaths.OPERATOR)\n\
         public class OperatorController {\n\
             @PostMapping(\"pageList\")\n\
             public String pageList() { return null; }\n\
             @GetMapping(\"list/{type}\")\n\
             public String list(@PathVariable(\"type\") String type) { return null; }\n\
             @RequestMapping(value = \"/both\", method = {RequestMethod.GET, RequestMethod.POST})\n\
             public String both() { return null; }\n\
             @RequestMapping({\"/multi\", \"/other\"})\n\
             public String multi() { return null; }\n\
             @PostMapping\n\
             public Long add() { return 1L; }\n\
             @PostPage(\"/page\")\n\
             public String page() { return null; }\n\
             /**\n\
              * 物理删除\n\
              * @ignore 内部接口\n\
              */\n\
             @DeleteMapping(\"delete\")\n\
             public String delete() { return null; }\n\
             @PutMapping(\"secret\")\n\
             private String secret() { return null; }\n\
         }\n",
    );
    src.add(
        "core/src/main/java/com/shop/SupplierController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/basic/supplier\")\n\
         public class SupplierController {\n\
             /**\n\
              * 新增供应商\n\
              * @ignore 走批量接口\n\
              */\n\
             @PostMapping(\"add\") public String add() { return null; }\n\
             @PostMapping(\"/basic/supplier/batch\") public String batch() { return null; }\n\
         }\n",
    );
    src.add(
        "core/src/main/java/com/shop/StatsController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @Controller\n\
         @RequestMapping(\"/stats\")\n\
         public class StatsController {\n\
             @RequestMapping(\"/user/**\") public String nested() { return null; }\n\
             @GetMapping(\"/missing\") public String missing() { return null; }\n\
         }\n",
    );
    src.add(
        "core/src/main/java/com/shop/NotAController.java",
        "package com.shop;\n\
         public class NotAController { public String pageList() { return null; } }\n",
    );
    src.add(
        "core/.apifox-helper.properties",
        "ignore.path = /stats/missing\nignore.method = com.shop.StatsController.nested\n",
    );
    src.add("core/src/main/resources/application.yml", "server:\n  servlet:\n    context-path: /api\n");
    src.add("core/src/main/resources/.code2api.properties", "class.prefix.path=${server.servlet.context-path}\n");
    src
}

fn shown(routes: &[Route]) -> Vec<String> {
    routes.iter().map(Route::display).collect()
}

#[test]
fn a_path_is_written_in_three_places_at_once() {
    let src = shop();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    assert_eq!(
        shown(&routes),
        vec![
            // the module prefix, the class path folded from an interface constant, the method path
            "POST /api/basic/operator/v1/pageList",
            "GET /api/basic/operator/v1/list/{type}",
            "GET /api/basic/operator/v1/both",
            "POST /api/basic/operator/v1/both",
            "/api/basic/operator/v1/multi",
            "/api/basic/operator/v1/other",
            "POST /api/basic/operator/v1",
            "POST /api/basic/operator/v1/page",
            "POST /api/basic/supplier/basic/supplier/batch",
        ],
        "two verbs, two paths, a bare mapping and a custom annotation, while @ignore and a private \
         handler stay out"
    );
    let page = routes.iter().find(|r| r.function == "page").expect("a meta-annotated handler");
    assert_eq!(page.method.as_deref(), Some("POST"), "the verb comes from the @PostMapping it carries");
    let list = routes.iter().find(|r| r.function == "list").unwrap();
    assert_eq!(
        (list.class.as_str(), list.line, list.file.as_str()),
        ("com.shop.OperatorController", 10, "core/src/main/java/com/shop/OperatorController.java"),
        "a route points at the handler it came from"
    );
}

#[test]
fn rules_drop_paths_and_methods_whatever_prefix_the_module_writes() {
    let src = shop();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let stats: Vec<String> =
        routes.iter().filter(|r| r.class == "com.shop.StatsController").map(Route::display).collect();
    assert_eq!(stats, Vec::<String>::new(), "`ignore.path` without the prefix, `ignore.method` by name");
    assert_eq!(
        cfg.book.dead().len(),
        0,
        "both rules were used: {:?}",
        cfg.book.dead().iter().map(|r| r.describe()).collect::<Vec<_>>()
    );
}

#[test]
fn a_repeated_prefix_is_written_once_when_the_project_asks() {
    let mut src = shop();
    src.add(
        "core/.code2api.properties",
        "option.x-processDuplicatedPaths=true\n[core]\nignore.class = com.shop.NotAController\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    assert_eq!(
        routes.iter().filter(|r| r.class == "com.shop.SupplierController").map(Route::display).collect::<Vec<_>>(),
        vec!["POST /api/basic/supplier/batch".to_string()],
        "the class prefix the method repeats is not written twice"
    );
}

#[test]
fn a_folded_path_keeps_the_text_it_could_not_read() {
    let mut src = MemorySources::new();
    src.add(
        "m/src/main/java/com/x/BrokenController.java",
        "package com.x;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(Missing.BASE)\n\
         public class BrokenController {\n\
             @GetMapping(\"${app.version}/list\") public String list() { return null; }\n\
         }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    assert_eq!(shown(&routes), vec!["GET /${app.version}/list".to_string()]);
    assert_eq!(
        routes[0].unresolved,
        vec!["Missing.BASE".to_string(), "app.version".to_string()],
        "reported rather than invented, and the class path it could not read drops out"
    );
}

#[test]
fn kotlin_arrays_of_paths_cross_with_the_method_path() {
    let mut src = MemorySources::new();
    src.add(
        "m/src/main/kotlin/com/x/ItemController.kt",
        "package com.x\n\
         import org.springframework.web.bind.annotation.*\n\
         @RestController\n\
         @RequestMapping(value = [\"/item\", \"/items\"])\n\
         class ItemController {\n\
             @GetMapping(\"detail/{id}\")\n\
             fun detail(@PathVariable id: Long): String = \"\"\n\
         }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    assert_eq!(
        shown(&scan(&index, &mut cfg)),
        vec!["GET /item/detail/{id}".to_string(), "GET /items/detail/{id}".to_string()]
    );
}

/// A controller written with the endpoint annotations on purpose, and the doc comment underneath.
fn described() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/java/com/shop/SpecController.java",
        "package com.shop;\n\
         import io.swagger.v3.oas.annotations.*;\n\
         import io.swagger.v3.oas.annotations.responses.ApiResponse;\n\
         import io.swagger.v3.oas.annotations.tags.Tag;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/spec\")\n\
         @Tag(name = \"规格\")\n\
         public class SpecController {\n\
             /**\n\
              * 注释里的标题\n\
              * 注释里的正文。\n\
              *\n\
              * @param page 分页页码\n\
              */\n\
             @Operation(summary = \"注解标题\", description = \"注解正文\", operationId = \"specPage\", tags = {\"分页\"}, deprecated = true)\n\
             @ApiResponse(responseCode = \"404\", description = \"没有这个页\")\n\
             @ApiResponses({@ApiResponse(code = 500, message = \"服务不可用\")})\n\
             @GetMapping(\"page\")\n\
             public String page(@RequestParam(defaultValue = \"1\") @Parameter(description = \"页码\", example = \"2\") Integer page,\n\
                               @Parameter(hidden = true) String secret,\n\
                               @ParameterObject Query query,\n\
                               @Hidden String gone) { return null; }\n\
             /**\n\
              * 只有注释。\n\
              * 这里还有正文。\n\
              */\n\
             @GetMapping(\"noted\")\n\
             public String noted() { return null; }\n\
             @Operation(hidden = true)\n\
             @GetMapping(\"gone\")\n\
             public String hidden() { return null; }\n\
         }\n",
    );
    src.add("core/src/main/java/com/shop/Query.java", "package com.shop;\npublic class Query { private String q; }\n");
    src
}

#[test]
fn the_endpoint_annotations_answer_for_the_endpoint() {
    let src = described();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    assert_eq!(
        shown(&routes),
        ["GET /spec/page", "GET /spec/noted"],
        "`@Operation(hidden = true)` takes a handler out, as `@ignore` does"
    );
    let page = routes.iter().find(|r| r.function == "page").unwrap();
    assert_eq!(page.summary.as_deref(), Some("注解标题"), "the annotation speaks before the comment");
    assert_eq!(page.description.as_deref(), Some("注解正文"));
    assert_eq!(page.operation_id.as_deref(), Some("specPage"));
    assert_eq!(page.tags, ["分页"], "`@Operation(tags)` outranks the class's `@Tag`");
    assert!(page.deprecated);
    assert_eq!(
        page.responses,
        vec![("404".to_string(), "没有这个页".to_string()), ("500".to_string(), "服务不可用".to_string())],
        "a repeated `@ApiResponse` and the list one both say the same"
    );
    let names: Vec<&str> = page.args.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["page", "query"], "`@Parameter(hidden)` and `@Hidden` leave the signature");
    let arg = &page.args[0];
    assert_eq!(arg.description.as_deref(), Some("页码"), "`@Parameter` is said before the `@param` line");
    assert_eq!(arg.example.as_deref(), Some("2"));
    assert!(!arg.required, "a parameter with a default is not one a request must carry");
    assert_eq!(page.args[1].source, Source::Model, "`@ParameterObject` is fields in the query, not one value");
    let noted = routes.iter().find(|r| r.function == "noted").unwrap();
    assert_eq!(noted.summary.as_deref(), Some("只有注释。"));
    assert_eq!(
        noted.description.as_deref(),
        Some("这里还有正文。"),
        "the comment's own paragraphs are the description"
    );
    assert_eq!(noted.tags, ["规格"], "a handler that names none takes the class's `@Tag`");
}

/// A controller written the way a 2.0 project writes one: `@Api`, `@ApiOperation`, `@ApiParam`,
/// `@ApiIgnore` — the same answers under the earlier names.
fn legacy() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "core/src/main/java/com/shop/OldController.java",
        "package com.shop;\n\
         import io.swagger.annotations.*;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/old\")\n\
         @Api(\"旧版分组\")\n\
         public class OldController {\n\
             @ApiOperation(value = \"旧版标题\", notes = \"旧版正文\", nickname = \"oldPage\", tags = {\"旧分页\"})\n\
             @GetMapping(\"page\")\n\
             public String page(@ApiParam(value = \"页码\", required = true) Integer page, @ApiIgnore String trace) {\n\
                 return null;\n\
             }\n\
             @ApiOperation(hidden = true)\n\
             @GetMapping(\"gone\")\n\
             public String hidden() { return null; }\n\
         }\n",
    );
    src
}

/// The same scan under the switches the 代码识别 page gives.
fn scanned_with(src: &MemorySources, prefs: &Prefs) -> Vec<Route> {
    let index = Index::scan_all(src);
    let mut cfg = Config::load_with(src, prefs);
    scan(&index, &mut cfg)
}

#[test]
fn turning_the_three_point_dialect_off_leaves_the_doc_comment_alone_to_answer() {
    let src = described();
    let off = Prefs { swagger3: Some(false), ..Default::default() };
    let routes = scanned_with(&src, &off);
    assert_eq!(
        shown(&routes),
        ["GET /spec/page", "GET /spec/noted", "GET /spec/gone"],
        "`@Operation(hidden = true)` is unread, so the handler is part of the API again"
    );
    let page = routes.iter().find(|r| r.function == "page").unwrap();
    assert_eq!(
        (page.summary.as_deref(), page.description.as_deref(), page.operation_id.as_deref()),
        (Some("注释里的标题"), Some("注释里的正文。"), None),
        "the comment says what the annotation no longer does, and the id was only ever written there"
    );
    assert_eq!(page.tags, Vec::<String>::new(), "the class's `@Tag` is unread and it wrote no comment");
    assert_eq!(
        page.responses,
        vec![("404".to_string(), "没有这个页".to_string()), ("500".to_string(), "服务不可用".to_string())],
        "`@ApiResponse` is a name both dialects write, so the other switch still reads it"
    );
    let names: Vec<&str> = page.args.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["page", "secret", "query", "gone"], "`@Parameter(hidden)` and `@Hidden` no longer speak");
    assert_eq!(page.args[0].description.as_deref(), Some("分页页码"), "the `@param` line is what is left to say it");
    assert_eq!(page.args[2].source, Source::Model, "an object nothing names is still read as a model");
    let noted = routes.iter().find(|r| r.function == "noted").unwrap();
    assert_eq!(noted.tags, Vec::<String>::new(), "the group name came from `@Tag`, not from the handler");
}

#[test]
fn turning_both_dialects_off_leaves_their_answers_unread() {
    let routes =
        scanned_with(&described(), &Prefs { swagger3: Some(false), swagger2: Some(false), ..Default::default() });
    let page = routes.iter().find(|r| r.function == "page").unwrap();
    assert_eq!(page.responses, Vec::<(String, String)>::new(), "with neither switch the name answers nothing");
    assert!(!page.deprecated, "`deprecated` was written inside `@Operation`");
    assert_eq!(page.args[0].example, None);
    assert!(!page.args[0].required, "a defaultValue written by Spring itself still says a request may leave it out");
}

#[test]
fn turning_the_two_point_dialect_off_leaves_the_2_0_words_unread() {
    let src = legacy();
    let routes = scanned_with(&src, &Prefs::default());
    let page = routes.iter().find(|r| r.function == "page").unwrap();
    assert_eq!(
        (page.summary.as_deref(), page.description.as_deref(), page.operation_id.as_deref(), page.tags.as_slice()),
        (Some("旧版标题"), Some("旧版正文"), Some("oldPage"), &["旧分页".to_string()][..]),
        "`@ApiOperation` answers the same questions `@Operation` does"
    );
    assert_eq!(shown(&routes), ["GET /old/page"], "`@ApiOperation(hidden = true)` takes the other handler out");
    assert_eq!(
        page.args.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
        ["page"],
        "`@ApiIgnore` keeps an argument out of the contract"
    );
    assert!(page.args[0].required, "`@ApiParam(required = true)`");

    let off = scanned_with(&src, &Prefs { swagger2: Some(false), ..Default::default() });
    assert_eq!(
        shown(&off),
        ["GET /old/page", "GET /old/gone"],
        "nothing hides the handler now, and `@Api` named no group either"
    );
    let bare = off.iter().find(|r| r.function == "page").unwrap();
    assert_eq!(bare.summary, None);
    assert_eq!(bare.tags, Vec::<String>::new());
    assert_eq!(bare.args.iter().map(|a| a.name.clone()).collect::<Vec<_>>(), ["page", "trace"]);
    assert!(bare.args[0].required, "with the mark unread, Spring rules: an argument a request must carry");
}

/// A controller written the way `eairp` writes them: no `@Tag`, the group named in the class comment,
/// the service held in the constructor, and handlers that say only which call they make.
fn delegated() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "erp/src/main/kotlin/com/shop/AssetController.kt",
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
             @PutMapping(\"status\")\n\
             fun updateStatus(\n\
                 @RequestParam(\"ids\") ids: List<Long>,\n\
                 @RequestParam(\"status\") status: Int,\n\
             ) = assetService.updateStatus(ids, status)\n\
             @GetMapping(\"echo\")\n\
             fun echo(@RequestParam one: Int) = plus(one)\n\
             @GetMapping(\"joined\")\n\
             fun joined(): String = assetService.title() + \"!\"\n\
             @Deprecated(\"该接口已废弃\")\n\
             @GetMapping(\"old\")\n\
             fun old(): String = assetService.title()\n\
             @GetMapping(\"messy\")\n\
             fun messy() = assetService.title() + \"!\"\n\
             @Operation(summary = \"注解说的分组\", hidden = true,)\n\
             @GetMapping(\"gone\")\n\
             fun gone() = assetService.addOrUpdate(AssetDTO())\n\
         }\n",
    );
    src.add(
        "erp/src/main/kotlin/com/shop/AssetService.kt",
        "package com.shop\n\
         interface AssetService {\n\
             fun addOrUpdate(assetDTO: AssetDTO): R<String>\n\
             fun updateStatus(ids: List<Long>, status: Int): R<String>\n\
             fun title(): String\n\
         }\n",
    );
    src.add("erp/src/main/kotlin/com/shop/Api.kt", "package com.shop\nclass R<T> { var data: T? = null }\n");
    src.add(
        "erp/src/main/kotlin/com/shop/AssetDTO.kt",
        "package com.shop\nclass AssetDTO { var name: String? = null }\n",
    );
    src
}

#[test]
fn the_class_comment_names_the_group_when_no_annotation_does() {
    let src = delegated();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let page = routes.iter().find(|r| r.function == "addOrUpdate").expect("the handler the class documents");
    assert_eq!(page.tags, ["固定资产表 前端控制器"], "the group is the Chinese comment, not the class name");
    assert_eq!(page.summary.as_deref(), Some("新增或修改资产"));
    assert_eq!(
        shown(&routes),
        [
            "POST /asset/addOrUpdate",
            "PUT /asset/status",
            "GET /asset/echo",
            "GET /asset/joined",
            "GET /asset/old",
            "GET /asset/messy",
        ],
        "`@Operation(hidden = true,)` written across lines with a trailing comma still takes a handler out"
    );
}

#[test]
fn a_handler_that_only_names_the_call_it_makes_answers_with_its_type() {
    let src = delegated();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let said = |name: &str| -> String {
        routes
            .iter()
            .find(|r| r.function == name)
            .and_then(|r| r.returns.as_ref())
            .map(|t| t.display())
            .unwrap_or_default()
    };
    let one = routes.iter().find(|r| r.function == "addOrUpdate").expect("the delegating handler");
    assert_eq!(said("addOrUpdate"), "R<String>", "read off the service the constructor holds");
    assert_eq!(one.returns_in.as_deref(), Some("com.shop.AssetService"), "and said to come from there");
    assert_eq!(said("updateStatus"), "R<String>", "however the handler writes out its own parameters");
    let classes = code2api::resolve::Classes::new(&index);
    let held = code2api::schema::Registry::new(&classes, &mut cfg)
        .shape_of_written(one.returns_in.as_deref().unwrap(), one.returns.as_ref().unwrap());
    assert_eq!(
        held,
        Some(json!({ "$ref": "#/components/schemas/RString" })),
        "the type is read in the file that wrote it, where its names have imports: {held:?}"
    );
    let own = routes.iter().find(|r| r.function == "joined").expect("the handler that names its answer");
    assert_eq!(own.returns_in, None, "a handler that writes its own return type says nothing extra");
    assert_eq!(said("messy"), "", "a body that goes past one call is not a shape worth guessing");
    assert_eq!(said("echo"), "", "a function of the controller itself is left unknown rather than sought");
}

/// `@Deprecated("该接口已废弃")` is Kotlin's, and the reason it carries is the sentence a caller of a
/// deprecated endpoint needs. Java's takes none.
#[test]
fn a_deprecation_says_itself_beside_the_flag() {
    let src = delegated();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let old = routes.iter().find(|r| r.function == "old").expect("the deprecated handler");
    assert!(old.deprecated);
    assert_eq!(old.description.as_deref(), Some("该接口已废弃"), "a handler with no comment carries the reason");
    let said = routes.iter().find(|r| r.function == "addOrUpdate").unwrap();
    assert!(!said.deprecated);
}

/// `@module` in a controller's class doc says which product its endpoints belong to, which is what
/// the import mapping is looked up by. Without it the source module — everything above `src/` — is.
#[test]
fn a_module_tag_decides_where_a_route_is_imported() {
    let mut src = MemorySources::new();
    src.add(
        "api/eairp-api/src/main/java/com/shop/ReportController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         /**\n\
          * 报表\n\
          * @module 门店端\n\
          */\n\
         @RestController\n\
         @RequestMapping(\"/report\")\n\
         public class ReportController {\n\
             @GetMapping(\"list\")\n\
             public String list() { return null; }\n\
         }\n",
    );
    src.add(
        "api/eairp-api/src/main/java/com/shop/PlainController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/plain\")\n\
         public class PlainController {\n\
             @GetMapping(\"x\")\n\
             public String x() { return null; }\n\
         }\n",
    );
    src.add(
        "api/eairp-api/src/main/java/com/shop/BillController.java",
        "package com.shop;\n\
         import org.springframework.web.bind.annotation.*;\n\
         /**\n\
          * 账单\n\
          * @module [会员端]\n\
          */\n\
         @RestController\n\
         @RequestMapping(\"/bill\")\n\
         public class BillController {\n\
             @GetMapping(\"y\")\n\
             public String y() { return null; }\n\
         }\n",
    );
    src.add(
        "api/eairp-api/src/main/kotlin/com/shop/EmployeeController.kt",
        "package com.shop\n\
         import org.springframework.web.bind.annotation.*\n\
         /**\n\
          * 员工\n\
          * @module [门店端]\n\
          */\n\
         @RestController\n\
         @RequestMapping(\"/employee\")\n\
         class EmployeeController {\n\
             @GetMapping(\"z\")\n\
             fun z(): String = \"\"\n\
         }\n",
    );
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let routes = scan(&index, &mut cfg);
    let module = |name: &str| routes.iter().find(|r| r.function == name).expect("the handler").module.clone();
    assert_eq!(module("list"), "门店端", "the class doc answers before the directory does");
    assert_eq!(module("x"), "api/eairp-api", "a nested module is named by everything above its src");
    assert_eq!(module("y"), "会员端", "the bracketed spelling is the same module name");
    assert_eq!(module("z"), "门店端", "a Kotlin class doc is read the same way");
}
