//! The signature a route carries beside its path: which request field fills each handler argument,
//! whether the request must carry it, and what the handler hands back. A container argument is not
//! part of the contract, and an argument the source cannot type is left out rather than guessed.

use code2api::resolve::{Config, Index, MemorySources};
use code2api::route::{Route, scan};

fn scanned(files: &[(&str, &str)]) -> Vec<Route> {
    let mut src = MemorySources::new();
    for (path, text) in files {
        src.add(path, text);
    }
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    scan(&index, &mut cfg)
}

/// The handlers written into one Java controller, in the order the file declares them.
fn java(body: &str) -> Vec<Route> {
    scanned(&[(
        "m/src/main/java/com/x/UserController.java",
        &format!(
            "package com.x;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             public class UserController {{\n{body}\n}}\n"
        ),
    )])
}

/// One handler's arguments as `name:source:required`, the shape most tests actually ask about.
fn bound(route: &Route) -> Vec<String> {
    route.args.iter().map(|p| format!("{}:{:?}:{}", p.name, p.source, p.required)).collect()
}

#[test]
fn each_binding_annotation_names_the_place_the_value_comes_from() {
    let routes = java(
        "    @GetMapping(\"/list/{type}\")\n\
         public ResponseEntity<User> list(@PathVariable(\"type\") String type,\n\
             @RequestParam(defaultValue = \"10\") int page, @RequestHeader(\"X-Tenant\") String tenant,\n\
             @RequestBody UserDto body, HttpServletRequest raw) { return null; }\n",
    );
    assert_eq!(
        bound(&routes[0]),
        vec![
            "type:Path:true".to_string(),
            "page:Query:false".to_string(),
            "X-Tenant:Header:true".to_string(),
            "body:Body:true".to_string(),
        ],
        "a container argument is not part of the contract, and a header is named as the request names it"
    );
    assert_eq!(routes[0].args[1].default.as_deref(), Some("10"));
    assert_eq!(routes[0].args[0].name, "type", "the path variable is named by the annotation, not the argument");
    assert_eq!(routes[0].args[2].ty.as_ref().map(|t| t.simple()), Some("String"));
    assert_eq!(routes[0].returns.as_ref().map(|t| t.simple()), Some("User"));
}

#[test]
fn an_unannotated_argument_is_a_parameter_or_a_model_by_its_type() {
    let routes = scanned(&[
        (
            "m/src/main/java/com/x/UserController.java",
            "package com.x;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             public class UserController {\n\
                 @GetMapping(\"/q\")\n\
                 public void q(String keyword, UserQuery query, Status status, MultipartFile file) {}\n\
             }\n",
        ),
        ("m/src/main/java/com/x/Status.java", "package com.x;\npublic enum Status { ON, OFF }\n"),
    ]);
    assert_eq!(
        bound(&routes[0]),
        vec![
            "keyword:Query:true".to_string(),
            "query:Model:false".to_string(),
            "status:Query:true".to_string(),
            "file:Form:true".to_string(),
        ],
        "a value and an enum arrive as request fields, an object is built from many of them, \
         and an upload is a part"
    );
    assert_eq!(routes[0].returns, None, "a void handler answers without a body");
}

#[test]
fn required_and_the_doc_line_carry_over() {
    let routes = java(
        "    /**\n\
         \x20* 分页查询用户\n\
         \x20* @param page 页码，从 1 开始\n\
         \x20*/\n\
         @GetMapping(\"/page\")\n\
         public String page(@RequestParam(required = false) Integer page) { return null; }\n",
    );
    assert_eq!(bound(&routes[0]), vec!["page:Query:false".to_string()]);
    assert_eq!(routes[0].args[0].description.as_deref(), Some("页码，从 1 开始"));
    assert_eq!(routes[0].summary.as_deref(), Some("分页查询用户"));
}

#[test]
fn kotlin_arguments_read_the_same_way() {
    let routes = scanned(&[(
        "m/src/main/kotlin/com/x/OrderController.kt",
        "package com.x\n\
         import org.springframework.web.bind.annotation.*\n\
         @RestController\n\
         class OrderController {\n\
         \x20   @GetMapping(\"/detail/{id}\")\n\
         \x20   fun detail(@PathVariable id: Long, @RequestPart file: MultipartFile, query: OrderQuery): User? = null\n\
         }\n",
    )]);
    assert_eq!(
        bound(&routes[0]),
        vec!["id:Path:true".to_string(), "file:Form:true".to_string(), "query:Model:false".to_string()]
    );
    let ret = routes[0].returns.clone().expect("a handler that returns a user");
    assert_eq!(ret.simple(), "User");
    assert!(ret.nullable, "nullability is part of what the response says");
}

#[test]
fn a_param_the_rules_drop_leaves_the_route_alone() {
    let routes = scanned(&[
        (
            "m/src/main/java/com/x/UserController.java",
            "package com.x;\n\
             import org.springframework.web.bind.annotation.*;\n\
             @RestController\n\
             public class UserController {\n\
                 @GetMapping(\"/list\")\n\
                 public String list(@RequestParam String kept, @RequestParam String traceId) { return null; }\n\
             }\n",
        ),
        ("m/.code2api.properties", "ignore.param = UserController.traceId\n"),
    ]);
    assert_eq!(bound(&routes[0]), vec!["kept:Query:true".to_string()]);
    assert_eq!(routes[0].display(), "GET /list");
}

#[test]
fn a_cookie_and_a_wrapped_response_are_still_read() {
    let routes = java(
        "    @PostMapping(\"/save\")\n\
         public HttpEntity<Saved> save(@CookieValue(\"sid\") String sid) { return null; }\n",
    );
    assert_eq!(bound(&routes[0]), vec!["sid:Cookie:true".to_string()]);
    assert_eq!(routes[0].returns.as_ref().map(|t| t.simple()), Some("Saved"));
}

#[test]
fn an_argument_with_no_type_to_read_is_left_out() {
    let routes =
        java("    @GetMapping(\"/x\")\n    public String x(@RequestParam String ok, other.Thing) { return null; }\n");
    assert_eq!(bound(&routes[0]), vec!["ok:Query:true".to_string()], "unnamed and untyped: nothing to document");
}
