//! JAX-RS resources read as routes: the verb written apart from the path, `MediaType` constants
//! folded, `@Context` stepped past, and the same handler read once when a class also answers Spring.

use code2api::config::Prefs;
use code2api::resolve::{Config, Index, MemorySources};
use code2api::route::{Route, Source, scan};

fn shop() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "api/src/main/java/com/shop/api/OrderApi.java",
        "package com.shop.api;\n\
         public interface OrderApi { String BASE = \"/orders\"; }\n",
    );
    src.add(
        "api/src/main/java/com/shop/api/OrderQuery.java",
        "package com.shop.api;\n\
         public class OrderQuery {\n\
             private Integer page;\n\
             private String sort;\n\
         }\n",
    );
    src.add(
        "api/src/main/java/com/shop/api/Order.java",
        "package com.shop.api;\n\
         public class Order { private Long id; private String no; }\n",
    );
    src.add(
        "shop/src/main/java/com/shop/OrderResource.java",
        "package com.shop;\n\
         import jakarta.ws.rs.*;\n\
         import jakarta.ws.rs.core.*;\n\
         import com.shop.api.OrderApi;\n\
         import com.shop.api.Order;\n\
         import com.shop.api.OrderQuery;\n\
         import io.swagger.v3.oas.annotations.Operation;\n\
         /**\n\
          * 订单查询\n\
          */\n\
         @Path(OrderApi.BASE)\n\
         @Produces(MediaType.APPLICATION_JSON)\n\
         @Consumes(MediaType.APPLICATION_FORM_URLENCODED)\n\
         public class OrderResource {\n\
             @GET\n\
             @Path(\"{id}\")\n\
             @Operation(summary = \"订单详情\")\n\
             public String detail(@PathParam(\"id\") Long id, @QueryParam(\"lang\") String lang,\n\
                     @BeanParam OrderQuery query, @MatrixParam(\"v\") String v, @HeaderParam(\"X-Token\") String token,\n\
                     @CookieParam(\"sid\") String sid, @FormParam(\"q\") String q, @Context UriInfo info) { return null; }\n\
             @POST\n\
             public Response create(Order in) { return null; }\n\
             @DELETE\n\
             @Path(\"{id}\")\n\
             @Produces(MediaType.TEXT_PLAIN)\n\
             public String remove(@PathParam(\"id\") Long id) { return null; }\n\
             /**\n\
              * 内部方法\n\
              * @ignore 不给调用方\n\
              */\n\
             @PATCH\n\
             @Path(\"hidden\")\n\
             public String patch() { return null; }\n\
             public String helper() { return null; }\n\
         }\n",
    );
    src
}

fn shown(routes: &[Route]) -> Vec<String> {
    routes.iter().map(Route::display).collect()
}

fn scanned(src: &MemorySources) -> Vec<Route> {
    let index = Index::scan_all(src);
    let mut cfg = Config::load(src);
    scan(&index, &mut cfg)
}

#[test]
fn a_resource_says_where_it_lives_and_a_verb_says_what_it_answers() {
    let routes = scanned(&shop());
    assert_eq!(
        shown(&routes),
        vec!["GET /orders/{id}".to_string(), "POST /orders".to_string(), "DELETE /orders/{id}".to_string()],
        "the verb is its own annotation, the path the class's plus the method's, and a method without a \
         verb is not an endpoint"
    );
    let detail = routes.iter().find(|r| r.function == "detail").unwrap();
    assert_eq!(detail.framework, "JAX-RS");
    assert_eq!(
        (detail.summary.as_deref(), detail.tags.as_slice()),
        (Some("订单详情"), &["订单查询".to_string()][..]),
        "the class's doc comment names the group and @Operation says what the endpoint is"
    );
}

#[test]
fn every_way_an_argument_is_bound_says_so() {
    let detail = scanned(&shop()).into_iter().find(|r| r.function == "detail").unwrap();
    let bound: Vec<(String, Source)> = detail.args.iter().map(|a| (a.name.clone(), a.source)).collect();
    assert_eq!(
        bound,
        vec![
            ("id".to_string(), Source::Path),
            ("lang".to_string(), Source::Query),
            ("query".to_string(), Source::Model),
            ("v".to_string(), Source::Query),
            ("X-Token".to_string(), Source::Header),
            ("sid".to_string(), Source::Cookie),
            ("q".to_string(), Source::Form),
        ],
        "`@MatrixParam` is filed under query because OpenAPI has no matrix position, a bound argument is \
         named what the request calls it, and the `@Context` one the container hands over is not part of \
         the contract"
    );
}

#[test]
fn a_media_type_written_as_the_apis_own_constant_is_still_a_media_type() {
    let routes = scanned(&shop());
    let detail = routes.iter().find(|r| r.function == "detail").unwrap();
    assert_eq!(
        (detail.produces.as_slice(), detail.consumes.as_slice()),
        (&["application/json".to_string()][..], &["application/x-www-form-urlencoded".to_string()][..]),
        "MediaType.APPLICATION_JSON lives in the API jar, so it is answered by name"
    );
    let remove = routes.iter().find(|r| r.function == "remove").unwrap();
    assert_eq!(remove.produces, vec!["text/plain".to_string()], "the method's own list replaces the class's");
}

#[test]
fn an_argument_nothing_names_is_the_body_and_response_says_no_body() {
    let create = scanned(&shop()).into_iter().find(|r| r.function == "create").unwrap();
    assert_eq!(
        create.args.iter().map(|a| (a.name.clone(), a.source)).collect::<Vec<_>>(),
        vec![("in".to_string(), Source::Body)]
    );
    assert_eq!(
        create.returns, None,
        "`Response` is built by the method, so the source does not name what a caller reads"
    );
}

#[test]
fn an_interface_that_carries_the_verbs_is_where_the_endpoint_is_read_from() {
    let mut src = MemorySources::new();
    src.add(
        "m/src/main/java/com/x/OrdersApi.java",
        "package com.x;\n\
         import jakarta.ws.rs.*;\n\
         import jakarta.ws.rs.core.MediaType;\n\
         @Path(\"/orders\")\n\
         @Produces(MediaType.APPLICATION_JSON)\n\
         public interface OrdersApi {\n\
             @GET\n\
             @Path(\"{id}\")\n\
             String detail(@PathParam(\"id\") Long id);\n\
         }\n",
    );
    src.add(
        "m/src/main/java/com/x/OrdersResource.java",
        "package com.x;\n\
         public class OrdersResource implements OrdersApi {\n\
             @Override public String detail(Long id) { return null; }\n\
         }\n",
    );
    let routes = scanned(&src);
    assert_eq!(
        shown(&routes),
        vec!["GET /orders/{id}".to_string()],
        "the implementation repeats no annotation, so the interface's reading is the one row"
    );
    assert_eq!(routes[0].class, "com.x.OrdersApi", "the row points at the source that wrote the contract");
}

#[test]
fn a_path_written_on_a_base_is_where_the_resource_under_it_lives() {
    let mut src = MemorySources::new();
    src.add(
        "m/src/main/java/com/x/OrdersBase.java",
        "package com.x;\n\
         import jakarta.ws.rs.*;\n\
         @Path(\"/orders\")\n\
         public abstract class OrdersBase {\n\
             @GET\n\
             @Path(\"count\")\n\
             public Integer count() { return 0; }\n\
         }\n",
    );
    src.add(
        "m/src/main/java/com/x/OrdersResource.java",
        "package com.x;\n\
         import jakarta.ws.rs.*;\n\
         public class OrdersResource extends OrdersBase {\n\
             @POST\n\
             public String add(String body) { return null; }\n\
         }\n",
    );
    let routes = scanned(&src);
    assert_eq!(
        shown(&routes),
        vec!["GET /orders/count".to_string(), "POST /orders".to_string()],
        "the resource writes no @Path of its own, so the base's answers for it"
    );
}

#[test]
fn a_handler_both_frameworks_read_is_listed_once_as_spring() {
    let mut src = MemorySources::new();
    src.add(
        "m/src/main/java/com/x/DualController.java",
        "package com.x;\n\
         import jakarta.ws.rs.*;\n\
         import org.springframework.web.bind.annotation.*;\n\
         @RestController\n\
         @RequestMapping(\"/u\")\n\
         @Path(\"/u\")\n\
         public class DualController {\n\
             @GetMapping(\"/{id}\")\n\
             @GET\n\
             @Path(\"/{id}\")\n\
             public String one() { return null; }\n\
         }\n",
    );
    let routes = scanned(&src);
    assert_eq!(shown(&routes), vec!["GET /u/{id}".to_string()]);
    assert_eq!(routes[0].framework, "Spring", "the framework asked first is the one that stays");
}

#[test]
fn turning_the_framework_off_leaves_the_rest_of_the_scan_alone() {
    let src = shop();
    let index = Index::scan_all(&src);
    let mut cfg = Config::load_with(&src, &Prefs { jaxrs: Some(false), ..Default::default() });
    assert_eq!(
        shown(&scan(&index, &mut cfg)),
        Vec::<String>::new(),
        "the project says HTTP in JAX-RS alone, so switching it off says no endpoints"
    );
}

#[test]
fn a_placeholder_in_the_resource_path_is_answered_from_the_module() {
    let mut src = shop();
    src.add("shop/src/main/resources/application.yml", "app:\n  base: /v2\n");
    src.add("shop/src/main/resources/.code2api.properties", "class.prefix.path=${app.base}\n");
    let routes = scanned(&src);
    assert_eq!(
        shown(&routes),
        vec!["GET /v2/orders/{id}".to_string(), "POST /v2/orders".to_string(), "DELETE /v2/orders/{id}".to_string(),],
        "the module prefix the rules file names lands in front of a folded `@Path` too"
    );
}
