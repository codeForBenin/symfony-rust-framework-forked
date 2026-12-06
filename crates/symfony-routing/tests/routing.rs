//! US-2.1 acceptance tests: declaring, matching and listing routes.

use axum::body::{Body, to_bytes};
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode, header};
use symfony_routing::{Route, Routes, Segment, route, route_prefix, routes};
use tower::ServiceExt;

#[route(GET, "/", name = "home")]
async fn home() -> &'static str {
    "home"
}

#[route_prefix("/blog")]
mod blog {
    use axum::extract::{OriginalUri, Path};
    use symfony_routing::{route, route_prefix};

    #[route(GET, r"/posts/{id<\d+>}", name = "post_show")]
    pub async fn show(Path(id): Path<u32>) -> String {
        format!("post {id}")
    }

    #[route([GET, POST], r"/{page<\d+>?1}", name = "blog_index")]
    pub async fn index(Path(page): Path<u32>, OriginalUri(uri): OriginalUri) -> String {
        format!("page {page} of {uri}")
    }

    #[route_prefix("/admin")]
    pub mod admin {
        use symfony_routing::route;

        #[route(DELETE, r"/posts/{id<\d+>}", name = "admin_post_delete")]
        pub async fn delete() -> &'static str {
            "deleted"
        }
    }
}

#[route(PUT, "/counter", name = "counter")]
async fn counter(State(start): State<u32>) -> String {
    start.to_string()
}

#[route(GET, r"/archive/{year<\d{4}>}/{slug<[^/]+>}", name = "archive")]
async fn archive() -> &'static str {
    "archive"
}

fn app() -> axum::Router {
    routes![home, blog::show, blog::index, blog::admin::delete].into_router()
}

async fn send(app: axum::Router, method: &str, uri: &str) -> (StatusCode, Option<String>, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let allow = response
        .headers()
        .get(header::ALLOW)
        .map(|v| v.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, allow, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn attribute_accepts_method_path_name_requirements_defaults_and_module_prefix() {
    let info = <blog::show as Route>::INFO;
    assert_eq!(info.name, "post_show");
    assert_eq!(info.methods, ["GET"]);
    assert_eq!(info.path, r"/blog/posts/{id<\d+>}");
    assert!(matches!(
        info.segments,
        [
            Segment::Static("blog"),
            Segment::Static("posts"),
            Segment::Param {
                name: "id",
                requirement: Some(r"\d+"),
                default: None
            },
        ]
    ));
    assert_eq!(<blog::index as Route>::INFO.methods, ["GET", "POST"]);
    assert_eq!(
        <blog::admin::delete as Route>::INFO.path,
        r"/blog/admin/posts/{id<\d+>}"
    );

    assert_eq!(send(app(), "GET", "/").await.2, "home");
    assert_eq!(send(app(), "GET", "/blog/posts/42").await.2, "post 42");
    assert_eq!(
        send(app(), "DELETE", "/blog/admin/posts/7").await.2,
        "deleted"
    );
    assert_eq!(send(app(), "POST", "/blog/3").await.2, "page 3 of /blog/3");
    // The default fills the missing segment; the handler still sees the URI it was sent.
    assert_eq!(
        send(app(), "GET", "/blog?sort=asc").await.2,
        "page 1 of /blog?sort=asc"
    );

    let with_state = routes![counter].with_state(41_u32);
    assert_eq!(send(with_state, "PUT", "/counter").await.2, "41");
}

#[tokio::test]
async fn url_breaking_requirements_is_404_and_wrong_method_is_405_with_allow() {
    let (status, _, _) = send(app(), "GET", "/blog/posts/abc").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(app(), "GET", "/nowhere").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let archive = || routes![archive].into_router();
    assert_eq!(
        send(archive(), "GET", "/archive/2026/hello").await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(archive(), "GET", "/archive/26/hello").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(archive(), "GET", "/archive/2026/a/b").await.0,
        StatusCode::NOT_FOUND
    );

    let (status, allow, _) = send(app(), "POST", "/blog/posts/42").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(allow.as_deref(), Some("GET, HEAD"));

    let (status, allow, _) = send(app(), "DELETE", "/blog/2").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(allow.as_deref(), Some("GET, HEAD, POST"));

    // HEAD is served by GET routes, as in Symfony and axum.
    let (status, _, _) = send(app(), "HEAD", "/blog/posts/42").await;
    assert_eq!(status, StatusCode::OK);
}

#[test]
fn debug_router_lists_name_methods_path_and_handler() {
    let routes: Routes = routes![home, blog::show, blog::index, blog::admin::delete];
    let table = routes.debug_router();
    let expected = r"
------------------- ---------- ----------------------------- ------------------------------
 Name                Method     Path                          Handler
------------------- ---------- ----------------------------- ------------------------------
 home                GET        /                             routing::home
 post_show           GET        /blog/posts/{id<\d+>}         routing::blog::show
 blog_index          GET|POST   /blog/{page<\d+>?1}           routing::blog::index
 admin_post_delete   DELETE     /blog/admin/posts/{id<\d+>}   routing::blog::admin::delete
------------------- ---------- ----------------------------- ------------------------------
";
    assert_eq!(table, &expected[1..]);
}

/// A duplicate name or a placeholder clash panics while the route table is
/// evaluated as a constant, and rustc quotes the panic's line in `core`
/// when the toolchain has the `rust-src` component, as CI installs it: the
/// frozen messages hold that line. Without the component, say what to
/// install rather than show a diff of one line.
fn require_rust_src() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let output = std::process::Command::new(&rustc)
        .args(["--print", "sysroot"])
        .output()
        .expect("run rustc --print sysroot");
    let sysroot = String::from_utf8(output.stdout).expect("a UTF-8 sysroot");
    let panic_rs =
        std::path::Path::new(sysroot.trim()).join("lib/rustlib/src/rust/library/core/src/panic.rs");
    assert!(
        panic_rs.is_file(),
        "these compile-fail cases expect the rust-src component, as CI installs it: run `rustup component add rust-src`"
    );
}

#[test]
fn duplicate_route_names_do_not_compile() {
    require_rust_src();
    trybuild::TestCases::new().compile_fail("tests/ui/duplicate/*.rs");
}

#[test]
fn malformed_routes_do_not_compile() {
    require_rust_src();
    trybuild::TestCases::new().compile_fail("tests/ui/malformed/*.rs");
}

#[tokio::test]
async fn application_fallback_does_not_replace_the_routes() {
    let app = routes![home]
        .into_router()
        .fallback(|| async { (StatusCode::NOT_FOUND, "custom") });
    assert_eq!(send(app.clone(), "GET", "/").await.2, "home");
    assert_eq!(send(app, "GET", "/absent").await.2, "custom");
}

#[tokio::test]
async fn table_without_root_route_leaves_root_to_the_application() {
    let app = routes![docs]
        .into_router()
        .route("/", axum::routing::get(|| async { "app home" }));
    assert_eq!(send(app, "GET", "/").await.2, "app home");
}

#[tokio::test]
async fn outer_middleware_sees_the_declared_path_as_matched_path() {
    let app =
        routes![home, blog::show, blog::index]
            .into_router()
            .layer(axum::middleware::from_fn(
                |req: axum::extract::Request, next: axum::middleware::Next| async move {
                    let matched = req
                        .extensions()
                        .get::<axum::extract::MatchedPath>()
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default();
                    let mut response = next.run(req).await;
                    response
                        .headers_mut()
                        .insert("x-matched", matched.parse().unwrap());
                    response
                },
            ));
    let matched = |uri: &'static str| {
        let app = app.clone();
        async move {
            let request = Request::get(uri).body(Body::empty()).unwrap();
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            response.headers()["x-matched"]
                .to_str()
                .unwrap()
                .to_string()
        }
    };
    assert_eq!(matched("/").await, "/");
    assert_eq!(matched("/blog/posts/42").await, "/blog/posts/{id}");
    assert_eq!(matched("/blog/2").await, "/blog/{page}");
}

#[route(GET, r"/decoded/{id<\d+>}/{slug}", name = "decoded")]
async fn decoded(Path((id, slug)): Path<(u32, String)>) -> String {
    format!("{id} {slug}")
}

#[tokio::test]
async fn requirements_see_the_decoded_segment() {
    let app = || routes![decoded].into_router();
    assert_eq!(send(app(), "GET", "/decoded/%34%32/x").await.2, "42 x");
    let (status, _, _) = send(app(), "GET", "/decoded/42/a%2Fb").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[route(GET, r"/space/{v<\s>}", name = "space")]
async fn space() -> &'static str {
    "space"
}

#[tokio::test]
async fn invalid_escape_is_checked_as_the_handler_receives_it() {
    // axum hands `%+9` to the handler unchanged, which is not whitespace.
    let (status, _, _) = send(routes![space].into_router(), "GET", "/space/%+9").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[route(GET, "/docs/{title?hello world}", name = "docs")]
async fn docs(Path(title): Path<String>) -> String {
    title
}

#[tokio::test]
async fn default_needing_escapes_reaches_the_handler() {
    assert_eq!(
        send(routes![docs].into_router(), "GET", "/docs").await.2,
        "hello world"
    );
}

#[tokio::test]
async fn default_on_a_uri_near_the_length_limit_still_reaches_the_handler() {
    let uri = format!("/docs?q={}", "a".repeat(65_520));
    let (status, _, body) = send(routes![docs].into_router(), "GET", &uri).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "hello world"));
}

#[route(GET, r"/books/{book<\d+>}/{page<\d+>?1}", name = "book_page")]
async fn book_page(Path((book, page)): Path<(u32, u32)>) -> String {
    format!("{book} {page}")
}

#[tokio::test]
async fn default_after_a_captured_placeholder_gives_every_value_once() {
    assert_eq!(
        send(routes![book_page].into_router(), "GET", "/books/3")
            .await
            .2,
        "3 1"
    );
}

#[route(GET, "/items/{id<.*>}", name = "item_any")]
async fn item_any() -> &'static str {
    "item"
}

#[route(GET, "/items/", name = "item_list")]
async fn item_list() -> &'static str {
    "list"
}

#[tokio::test]
async fn placeholder_never_matches_an_empty_segment() {
    let app = routes![item_any, item_list].into_router();
    assert_eq!(send(app, "GET", "/items/").await.2, "list");
}

#[route_prefix("/api")]
mod api {
    use symfony_routing::route as endpoint;

    #[rustfmt::skip]
    #[endpoint(GET, "/users", name = "api_users",)]
    pub async fn users() -> &'static str {
        "users"
    }
}

#[tokio::test]
async fn prefix_applies_to_aliased_route_with_trailing_comma() {
    assert_eq!(<api::users as Route>::INFO.path, "/api/users");
    assert_eq!(
        send(routes![api::users].into_router(), "GET", "/api/users")
            .await
            .2,
        "users"
    );
}

#[route_prefix("/tasks")]
mod tasks {
    use symfony_routing::route as main;

    #[main(GET, "/", name = "tasks")]
    pub async fn list() -> &'static str {
        "tasks"
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn run() -> &'static str {
        "ran"
    }
}

#[test]
fn prefix_leaves_other_crates_attributes_alone() {
    let table: Routes = routes![tasks::list];
    assert_eq!(table.infos().next().unwrap().path, "/tasks/");
    assert_eq!(tasks::run(), "ran");
}

#[route(GET, "/edits/{id}/edit", name = "edit")]
async fn edit(Path(id): Path<String>) -> String {
    format!("edit {id}")
}

#[route(GET, "/edits/{slug}/preview", name = "preview")]
async fn preview(Path(slug): Path<String>) -> String {
    format!("preview {slug}")
}

#[tokio::test]
async fn placeholders_named_differently_on_different_paths_coexist() {
    let app = || routes![edit, preview].into_router();
    assert_eq!(send(app(), "GET", "/edits/1/edit").await.2, "edit 1");
    assert_eq!(send(app(), "GET", "/edits/a/preview").await.2, "preview a");
}

#[route(GET, "/names/dot", name = "post.show")]
async fn dotted_name() {}

#[route(GET, "/names/escaped", name = "post_x2e_show")]
async fn escaped_looking_name() {}

#[route(GET, "/names/escaped2", name = "post_x2eshow")]
async fn escaped_looking_name_2() {}

#[test]
fn distinct_route_names_never_clash() {
    let table: Routes = routes![dotted_name, escaped_looking_name, escaped_looking_name_2];
    assert_eq!(table.infos().count(), 3);
}

#[route(GET, r"/shop/{category}/{page<\d+>?1}", name = "shop")]
async fn shop(axum::Extension(route): axum::Extension<symfony_routing::MatchedRoute>) -> String {
    format!("{} {:?}", route.name(), route.params())
}

#[tokio::test]
async fn matched_route_and_its_params_reach_the_handler_and_the_response() {
    let app = || routes![home, shop].into_router();
    assert_eq!(
        send(app(), "GET", "/shop/t%20shirts/3").await.2,
        r#"shop [("category", "t shirts"), ("page", "3")]"#
    );
    // The default fills the omitted placeholder.
    assert_eq!(
        send(app(), "GET", "/shop/hats").await.2,
        r#"shop [("category", "hats"), ("page", "1")]"#
    );
    let response = app()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let matched = response
        .extensions()
        .get::<symfony_routing::MatchedRoute>()
        .expect("the response carries the matched route");
    assert_eq!(matched.name(), "home");
    assert_eq!(matched.info().path, "/");
    assert!(matched.params().is_empty());
}

#[route(GET, "/crash/{id}", name = "crash")]
async fn crash() -> &'static str {
    panic!("the handler crashed")
}

#[tokio::test]
async fn route_recorder_learns_the_route_of_a_panicking_handler() {
    let recorder = symfony_routing::RouteRecorder::default();
    let mut request = Request::get("/crash/9").body(Body::empty()).unwrap();
    request.extensions_mut().insert(recorder.clone());
    let app = routes![crash].into_router();
    let outcome = tokio::spawn(app.oneshot(request)).await;
    assert!(outcome.unwrap_err().is_panic());
    let matched = recorder.get().expect("recorded before the handler ran");
    assert_eq!(matched.name(), "crash");
    assert_eq!(matched.params(), [("id", "9".to_owned())]);
}
