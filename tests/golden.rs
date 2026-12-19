//! Routes the way real projects write them, ported from the shapes the IDE's own Spring index
//! tests: file-level and class-level constants, arrays of paths, Kotlin templates, a verb fixed on
//! the class and left out on the method, and the classes that answer nothing.

use code2api::resolve::{Config, Index, MemorySources};
use code2api::route::{Route, scan};

fn routes(files: &[(&str, &str)]) -> Vec<Route> {
    let mut src = MemorySources::new();
    for (path, text) in files {
        src.add(path, text);
    }
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    scan(&index, &mut cfg)
}

/// The endpoints as one sorted list, so a test says what the project serves rather than the order
/// the scanner happened to walk the file in.
fn served(files: &[(&str, &str)]) -> Vec<String> {
    let mut shown = routes(files).iter().map(Route::display).collect::<Vec<_>>();
    shown.sort();
    shown
}

const JAVA: &str = "m/src/main/java/com/example/UserController.java";
const KOTLIN: &str = "m/src/main/kotlin/com/example/OrderController.kt";

#[test]
fn a_path_written_with_the_file_and_class_constants_folds_to_one_string() {
    let shown = served(&[(
        JAVA,
        "package com.example.demo.web;\n\
         import org.springframework.web.bind.annotation.*;\n\
         /** Users { not a brace } */\n\
         @RestController\n\
         @RequestMapping(UserController.BASE + \"/users\")\n\
         public class UserController {\n\
             static final String BASE = \"/api\";\n\
             private static final String BY_ID = \"/{id}\";\n\
             @GetMapping\n\
             public List<User> list() { return null; } // \"}\" in a comment\n\
             @GetMapping(BY_ID)\n\
             public User get() { if (x) { throw new IllegalArgumentException(\"{\"); } return null; }\n\
             @PostMapping(value = {\"\", \"/new\"}, produces = \"application/json\")\n\
             public User create() { return null; }\n\
             @RequestMapping(path = \"/{id:\\\\d+}/avatar\", method = RequestMethod.PUT)\n\
             public void avatar() {}\n\
             @DeleteMapping(path = BY_ID, params = \"force=true\", headers = \"X-Api=1\")\n\
             public void delete() {}\n\
             @org.springframework.web.bind.annotation.PatchMapping(\"/{id}/name\")\n\
             public void rename() {}\n\
             public void helper() {}\n\
         }\n",
    )]);
    assert_eq!(
        shown,
        vec![
            "DELETE /api/users/{id}",
            "GET /api/users",
            "GET /api/users/{id}",
            "PATCH /api/users/{id}/name",
            "POST /api/users",
            "POST /api/users/new",
            "PUT /api/users/{id:\\d+}/avatar",
        ],
        "an empty item in a path array is the class path itself, and an unmapped method is not a route"
    );
}

#[test]
fn kotlin_writes_paths_as_templates_arrays_and_companion_constants() {
    let shown = served(&[(
        KOTLIN,
        "package com.example.demo.web\n\
         import org.springframework.web.bind.annotation.*\n\
         const val API = \"/api/v2\"\n\
         @RestController\n\
         @RequestMapping(API)\n\
         class OrderController(private val service: OrderService) {\n\
             companion object {\n\
                 const val ORDERS = \"/orders\"\n\
             }\n\
             @GetMapping(\"\\${ORDERS}/{id}\", ORDERS + \"/by-id/{id}\")\n\
             fun get(@PathVariable id: Long): Order = service.get(id)\n\
             @PostMapping(ORDERS)\n\
             suspend fun create(@RequestBody order: NewOrder): Order = service.create(order)\n\
             @RequestMapping(value = [ORDERS + \"/search\"], method = [RequestMethod.POST, RequestMethod.GET])\n\
             fun search(@RequestParam(\"q\") query: String) = service.search(query)\n\
         }\n\
         data class NewOrder(val item: String, val quantity: Int)\n",
    )]);
    assert_eq!(
        shown,
        vec![
            "GET /api/v2/orders/by-id/{id}".to_string(),
            "GET /api/v2/orders/search".to_string(),
            "GET /api/v2/orders/{id}".to_string(),
            "POST /api/v2/orders".to_string(),
            "POST /api/v2/orders/search".to_string(),
        ],
        "a top-level const, a companion const, a template hole, an array of paths and a Kotlin verb list"
    );
}

#[test]
fn a_class_verb_answers_for_the_method_that_leaves_it_out() {
    let shown = served(&[(
        JAVA,
        "package com.example;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @Controller\n\
         @RequestMapping(value = \"/a\", method = RequestMethod.POST)\n\
         public class A { @RequestMapping(\"/b\") public String b() { return \"\"; } }\n",
    )]);
    assert_eq!(shown, vec!["POST /a/b".to_string()], "the method keeps the class's verb");

    let shown = served(&[(
        JAVA,
        "package com.example;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         public class D { @RequestMapping(\"/b\") public String b() { return \"\"; } }\n",
    )]);
    assert_eq!(shown, vec!["/b".to_string()], "with nothing to inherit, the route answers any verb");
}

#[test]
fn classes_that_do_not_serve_http_answer_nothing() {
    let shown = served(&[
        ("m/src/main/java/com/example/Holder.java", "@Service\nclass Holder { @GetMapping(\"/x\") void a() {} }\n"),
        ("m/src/main/java/com/example/Empty.java", "class Empty {}\n"),
        (
            "m/src/main/java/com/example/Plain.java",
            "package com.example;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @Controller class Inner { @GetMapping(\"/inner\") public String i() { return \"\"; } }\n",
        ),
    ]);
    assert_eq!(shown, vec!["GET /inner".to_string()], "a bean and a class without mappings are not controllers");
}

#[test]
fn an_inherited_mapping_supplies_the_prefix_and_the_verb() {
    let shown = served(&[
        (
            "m/src/main/java/com/example/BaseController.java",
            "package com.example;\n\
             import org.springframework.web.bind.annotation.RequestMapping;\n\
             import org.springframework.web.bind.annotation.RequestMethod;\n\
             public abstract class BaseController {\n\
             }\n",
        ),
        (
            "m/src/main/java/com/example/ApiBase.java",
            "package com.example;\n\
             import org.springframework.web.bind.annotation.RequestMapping;\n\
             import org.springframework.web.bind.annotation.RequestMethod;\n\
             @RequestMapping(value = \"/v1\", method = RequestMethod.PUT)\n\
             public interface ApiBase {\n\
             }\n",
        ),
        (
            "m/src/main/java/com/example/ThingController.java",
            "package com.example;\n\
             import org.springframework.web.bind.annotation.RequestMapping;\n\
             public class ThingController implements ApiBase {\n\
                 @RequestMapping(\"thing\") public String thing() { return \"\"; }\n\
             }\n",
        ),
    ]);
    assert_eq!(
        shown,
        vec!["PUT /v1/thing".to_string()],
        "a mapped interface is where a team puts the prefix, and the implementing class is what serves it"
    );
}

#[test]
fn constants_of_other_files_and_modules_are_part_of_the_path() {
    let shown = served(&[
        (
            "common/src/main/java/com/acme/common/AppServiceDefine.java",
            "package com.acme.common;\npublic interface AppServiceDefine { String API_WEBAPI_PREFIX = \"/api\"; }\n",
        ),
        (
            "cockpit/src/main/java/com/acme/cockpit/CockpitApiDefine.java",
            "package com.acme.cockpit;\n\
             public interface CockpitApiDefine { String API_COCKPIT_PREFIX = \"/cockpit\"; String PATH_MAP = \"/map\"; }\n",
        ),
        (
            "cockpit/src/main/java/com/acme/cockpit/web/CockpitMapController.java",
            "package com.acme.cockpit.web;\n\
             import com.acme.common.AppServiceDefine;\n\
             import com.acme.cockpit.CockpitApiDefine;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             @RequestMapping(AppServiceDefine.API_WEBAPI_PREFIX + CockpitApiDefine.API_COCKPIT_PREFIX)\n\
             public class CockpitMapController {\n\
                 @GetMapping(CockpitApiDefine.PATH_MAP + \"/layers\")\n\
                 public String layers() { return \"\"; }\n\
             }\n",
        ),
    ]);
    assert_eq!(shown, vec!["GET /api/cockpit/map/layers".to_string()], "two modules' interfaces, one path");

    let shown = served(&[
        ("p/src/main/java/com/a/Paths.java", "package com.a;\npublic interface Paths { String ROOT = \"/a\"; }\n"),
        ("p/src/main/java/com/b/Paths.java", "package com.b;\npublic interface Paths { String ROOT = \"/b\"; }\n"),
        (
            "p/src/main/java/com/app/C.java",
            "package com.app;\n\
             import com.b.Paths;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             class C { @GetMapping(Paths.ROOT) String get() { return \"\"; } }\n",
        ),
    ]);
    assert_eq!(shown, vec!["GET /b".to_string()], "the class the file imports, not the other one of the same name");
}

#[test]
fn a_constant_inherited_or_statically_imported_names_the_path() {
    let shown = served(&[
        (
            "p/src/main/java/com/acme/common/AppServiceDefine.java",
            "package com.acme.common;\npublic interface AppServiceDefine { String API = \"/api\"; }\n",
        ),
        (
            "p/src/main/java/com/acme/web/Routes.java",
            "package com.acme.web;\n\
             import com.acme.common.AppServiceDefine;\n\
             public final class Routes { public static final String ORDERS = AppServiceDefine.API + \"/orders\"; }\n",
        ),
        (
            "p/src/main/java/com/acme/web/BaseController.java",
            "package com.acme.web;\n\
             public abstract class BaseController { protected static final String ITEMS = \"/items\"; }\n",
        ),
        (
            "p/src/main/java/com/acme/web/OrderController.java",
            "package com.acme.web;\n\
             import static com.acme.web.Routes.ORDERS;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             @RequestMapping(ORDERS)\n\
             public class OrderController extends BaseController {\n\
                 @GetMapping(ITEMS + \"/{id}\") public String item() { return \"\"; }\n\
             }\n",
        ),
    ]);
    assert_eq!(
        shown,
        vec!["GET /api/orders/items/{id}".to_string()],
        "a static import, a constant built from another class, and one the base class declares"
    );
}

#[test]
fn a_nested_constant_class_and_a_name_that_is_not_there() {
    let shown = served(&[
        (
            "p/src/main/java/api/Paths.java",
            "package api;\n\
             public final class Paths {\n\
                 public static final class V1 { public static final String X = \"/nested\"; }\n\
             }\n",
        ),
        (
            "p/src/main/java/web/C.java",
            "package web;\n\
             import api.Paths;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             public class C { @GetMapping(Paths.V1.X) String a() { return \"\"; } @GetMapping(Missing.PATH) String b() { return \"\"; } }\n",
        ),
    ]);
    assert_eq!(
        shown,
        vec!["GET /".to_string(), "GET /nested".to_string()],
        "a class reached through its outer folds, and an unknown name keeps its route with the text reported"
    );
    let found = routes(&[(
        "p/src/main/java/web/C.java",
        "@RestController\nclass C { @GetMapping(Missing.PATH) String b() { return \"\"; } }\n",
    )]);
    assert_eq!(found[0].unresolved, vec!["Missing.PATH".to_string()]);
}

#[test]
fn a_path_placeholder_is_answered_from_the_module_s_own_config() {
    let mut src = MemorySources::new();
    src.add(
        "api/src/main/java/com/example/VersionedController.java",
        "package com.example;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"${api.version}/thing\")\n\
         public class VersionedController { @GetMapping(\"list\") public String list() { return \"\"; } }\n",
    );
    src.add("api/src/main/resources/application.yml", "api:\n  version: v3\n");
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let found = scan(&index, &mut cfg);
    assert_eq!(found.iter().map(Route::display).collect::<Vec<_>>(), vec!["GET /v3/thing/list".to_string()]);
    assert_eq!(found[0].unresolved, Vec::<String>::new(), "answered, so nothing is left to report");

    // The value lives in another module: this one's own config is what counts.
    let mut other = MemorySources::new();
    other.add(
        "api/src/main/java/com/example/VersionedController.java",
        "package com.example;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"${api.version}/thing\")\n\
         public class VersionedController { @GetMapping(\"list\") public String list() { return \"\"; } }\n",
    );
    other.add("service/src/main/resources/application.yml", "api:\n  version: v3\n");
    let index = Index::scan_all(&other);
    let mut cfg = Config::load(&other);
    let found = scan(&index, &mut cfg);
    assert_eq!(
        found.iter().map(Route::display).collect::<Vec<_>>(),
        vec!["GET /${api.version}/thing/list".to_string()],
        "a placeholder this module does not answer stays as written rather than being guessed"
    );
    assert_eq!(found[0].unresolved, vec!["api.version".to_string()]);
}
