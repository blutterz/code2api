//! Resolution over a realistic tree: two Maven modules, a rules file, profile config, and the
//! constants a controller writes instead of a literal path. This is the contract the route scanner
//! and the schema builder consume, so it is pinned here rather than in one module's unit tests.

use code2api::config::{Attr, What};
use code2api::lang::jvm::ClassKind;
use code2api::resolve::{Classes, Config, Folder, Index, MemorySources, Via};

fn eairp() -> MemorySources {
    let mut src = MemorySources::new();
    src.add(
        "eairp-common/src/main/java/com/eairp/common/PageQuery.java",
        "package com.eairp.common;\n\
         public class PageQuery {\n\
             private Integer pageNum;\n\
             private Integer pageSize;\n\
             public Integer getPageNum() { return pageNum; }\n\
         }\n",
    );
    src.add(
        "eairp-common/src/main/java/com/eairp/common/ApiPaths.java",
        "package com.eairp.common;\n\
         public interface ApiPaths {\n\
             String V1 = \"/v1\";\n\
             String ORDER = \"/order\" + V1;\n\
         }\n",
    );
    src.add(
        "eairp-order/src/main/java/com/eairp/order/OrderController.java",
        "package com.eairp.order;\n\
         import com.eairp.common.ApiPaths;\n\
         import com.eairp.common.PageQuery;\n\
         import com.eairp.order.domain.Order;\n\
         import java.util.List;\n\
         @RestController\n\
         @RequestMapping(ApiPaths.ORDER)\n\
         public class OrderController {\n\
             @GetMapping(\"/list\")\n\
             public List<Order> list(OrderQuery query) { return null; }\n\
             @PostMapping\n\
             public Long add(@RequestBody Order order) { return 1L; }\n\
         }\n",
    );
    src.add(
        "eairp-order/src/main/java/com/eairp/order/OrderQuery.java",
        "package com.eairp.order;\n\
         import com.eairp.common.PageQuery;\n\
         public class OrderQuery extends PageQuery {\n\
             private String state;\n\
             public String getState() { return state; }\n\
         }\n",
    );
    src.add(
        "eairp-order/src/main/java/com/eairp/order/domain/Order.java",
        "package com.eairp.order.domain;\n\
         import java.math.BigDecimal;\n\
         import java.time.LocalDateTime;\n\
         public class Order {\n\
             private Long id;\n\
             private String remark;\n\
             private BigDecimal amount;\n\
             private LocalDateTime createdTime;\n\
             private List<OrderItem> items;\n\
             public static class OrderItem { private Long skuId; }\n\
         }\n",
    );
    src.add(
        "eairp-order/.apifox-helper.properties",
        "# 忽略审计字段\nignore.field = com.eairp.order.domain.Order.createdTime, remark\n\
         class.prefix.path=${server.servlet.context-path}\n\
         json.rule.convert[java.lang.Long]=java.lang.String\n",
    );
    src.add(
        "eairp-order/src/main/resources/application.yml",
        "server:\n  servlet:\n    context-path: /api\nspring:\n  profiles:\n    active: dev\n",
    );
    src.add("eairp-order/src/main/resources/application-dev.yml", "server:\n  servlet:\n    context-path: /dev-api\n");
    // Copied by Maven: the same file under target/ must not be read or parsed.
    src.add("eairp-order/target/classes/application.yml", "server:\n  servlet:\n    context-path: /wrong\n");
    src.add("eairp-order/target/generated-sources/Extra.java", "package gen;\npublic class Extra {}\n");
    src
}

#[test]
fn the_tree_is_indexed_without_touching_build_output() {
    let src = eairp();
    let index = Index::scan_all(&src);
    assert_eq!(index.len(), 5, "the copied sources under target/ are skipped");
    assert!(index.type_of("gen.Extra").is_none());
    assert_eq!(index.issues, vec![]);

    let order = index.type_of("com.eairp.order.domain.Order").unwrap();
    assert_eq!(order.kind, ClassKind::Class);
    assert!(index.type_of("com.eairp.order.domain.Order.OrderItem").is_some(), "nested types are indexed");
}

#[test]
fn a_controller_resolves_its_arguments_and_returns() {
    let src = eairp();
    let index = Index::scan_all(&src);
    let classes = Classes::new(&index);
    let file = index.model("eairp-order/src/main/java/com/eairp/order/OrderController.java").unwrap();
    let controller = classes.at("com.eairp.order.OrderController").unwrap();

    let list = controller.class.fns().find(|f| f.name == "list").unwrap();
    let query = classes.resolve(file, controller.fqn, &list.params[0].ty.as_ref().unwrap().display());
    assert_eq!((query.fqn.as_str(), query.via), ("com.eairp.order.OrderQuery", Via::Package));
    let ret = list.ret.as_ref().unwrap();
    let wrapper = classes.resolve(file, controller.fqn, ret.simple());
    assert_eq!(
        (wrapper.fqn.as_str(), wrapper.via),
        ("java.util.List", Via::Import),
        "the wrapper, named by the file's own import"
    );
    assert!(classes.decl(&wrapper).is_none(), "and it has no project file");
    let element = classes.resolve(file, controller.fqn, &ret.args()[0].display());
    assert_eq!((element.fqn.as_str(), element.via), ("com.eairp.order.domain.Order", Via::Import), "and its element");

    // A search DTO inherits the paging fields from the other module.
    let query_decl = classes.decl(&query).unwrap();
    let chain: Vec<&str> = classes.supers(&query_decl).iter().map(|d| d.fqn).collect();
    assert_eq!(chain, vec!["com.eairp.order.OrderQuery", "com.eairp.common.PageQuery"]);
}

#[test]
fn a_route_written_as_a_constant_reaches_the_path() {
    let src = eairp();
    let index = Index::scan_all(&src);
    let classes = Classes::new(&index);
    let fold = Folder::new(&classes);
    let file = index.model("eairp-order/src/main/java/com/eairp/order/OrderController.java").unwrap();
    let ann = file.types()[0].ann("RequestMapping").unwrap();
    assert_eq!(
        fold.strings(file, "com.eairp.order.OrderController", ann, "value"),
        vec!["/order/v1".to_string()],
        "an interface constant built from another one"
    );
}

#[test]
fn rules_and_config_apply_per_module() {
    let src = eairp();
    let mut cfg = Config::load(&src);
    assert!(cfg.issues.is_empty(), "{:?}", cfg.issues);
    let order_file = "eairp-order/src/main/java/com/eairp/order/OrderController.java";

    let prefix = cfg.prefix_path(order_file).expect("the module declares one");
    assert_eq!((prefix.text.as_str(), prefix.is_complete()), ("/dev-api", true));

    let book = &mut cfg.book;
    assert_eq!(
        book.ask(Attr::Convert, &code2api::config::Site::new(order_file, "java.lang.Long", "id", &[])).as_deref(),
        Some("java.lang.String"),
        "a documented conversion reaches the schema layer"
    );
    assert!(book.is_ignored(
        What::Field,
        &code2api::config::Site::new(order_file, "com.eairp.order.domain.Order", "remark", &[]),
        false
    ));
    assert!(
        !book.is_ignored(
            What::Field,
            &code2api::config::Site::new(
                "eairp-common/src/main/java/P.java",
                "com.eairp.common.PageQuery",
                "remark",
                &[]
            ),
            false
        ),
        "the rules file belongs to one module"
    );
}

#[test]
fn a_module_is_what_sits_above_its_src_root() {
    use code2api::resolve::module_of;
    assert_eq!(module_of("eairp-order/src/main/java/com/eairp/order/OrderController.java"), "eairp-order");
    assert_eq!(module_of("common/common-all/src/main/java/P.java"), "common/common-all");
    assert_eq!(module_of("common/common-all/src/test/java/PTest.java"), "common/common-all");
    assert_eq!(module_of("src/main/java/P.java"), "", "a single-module project has one root module");
    assert_eq!(module_of("common/common-all/.code2api.properties"), "common");
    assert_eq!(module_of("README.md"), "");
    assert_eq!(module_of("eairp-order/pom.xml"), "eairp-order");
}
