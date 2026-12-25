//! The demo project a reader tries the plugin against, checked against the routes it should show.
//! If a scanner change moves one of these, the sample and the docs written from it go stale together.

use code2api::resolve::{Config, Index, MemorySources, is_build_output, is_source};
use code2api::route::{Route, scan};
use std::path::{Path, PathBuf};

fn served(dir: &Path) -> Vec<String> {
    let mut src = MemorySources::new();
    walk(dir, dir, &mut src);
    let index = Index::scan_all(&src);
    let mut cfg = Config::load(&src);
    let mut shown = scan(&index, &mut cfg).iter().map(Route::display).collect::<Vec<_>>();
    shown.sort();
    shown
}

fn walk(root: &Path, dir: &Path, src: &mut MemorySources) {
    for entry in std::fs::read_dir(dir).expect("the sample project is part of the repository") {
        let path = entry.unwrap().path();
        let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if is_build_output(&relative) {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, src);
        } else if is_source(&relative) || relative.ends_with(".properties") || relative.ends_with(".yml") {
            src.add(&relative, &std::fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn the_sample_project_serves_the_routes_its_files_say() {
    let shown = served(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/demo-api"));
    assert_eq!(
        shown,
        vec![
            // The gateway prefix from .apifox-helper.properties, answered from application.yml.
            "DELETE /demo/api/v1/users/{id}",
            "DELETE /demo/shop/v1/orders/{id}",
            // A JAX-RS resource beside the Spring controllers: the verb is its own annotation.
            "GET /demo/api/v1/coupons/{id}",
            "GET /demo/api/v1/products/search",
            "GET /demo/api/v1/products/{id}",
            // A WebFlux controller beside the MVC ones: the annotations are the same, the answer is wrapped.
            "GET /demo/api/v1/reviews",
            "GET /demo/api/v1/reviews/{id}",
            "GET /demo/api/v1/users",
            // A path variable written as a regular expression stays as the source wrote it.
            "GET /demo/api/v1/users/{id:\\d+}",
            "GET /demo/shop/v1/orders/list",
            // A custom annotation that carries @RequestMapping(method = GET) answers GET.
            "GET /demo/shop/v1/orders/page",
            "GET /demo/shop/v1/orders/search",
            "POST /demo/api/v1/coupons",
            "POST /demo/api/v1/reviews",
            "POST /demo/api/v1/users",
            "POST /demo/api/v1/users/create",
            "POST /demo/shop/v1/orders/list",
            "POST /demo/shop/v1/orders/search",
        ],
        "@ignore on a handler and an unmapped method stay out, as does anything the sample does not declare"
    );
}
