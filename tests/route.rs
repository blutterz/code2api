//! Routes over a realistic tree: literal paths without a leading slash, a path written as an
//! interface constant, a custom mapping annotation, the ignore rules in both spellings, and the
//! module prefix from `application.yml` — the shapes `eairp`'s controllers actually use.

use code2api::resolve::{Config, Index, MemorySources};
use code2api::route::{Route, Source, scan};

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
