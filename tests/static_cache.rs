//! The app's own files are revalidated every time (no-cache + ETag); only the font may be kept.
//! Without this a phone kept running old files after a deploy, sometimes new ones beside old.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use sqlx::PgPool;
use tower::ServiceExt;

fn app(pool: PgPool, dir: &std::path::Path) -> Router {
    router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: dir.to_str().unwrap().into(),
            api_key: None,
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    )
}

async fn get(app: &Router, method: &str, path: &str, headers: &[(&str, &str)]) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (status, h) = (res.status(), res.headers().clone());
    (status, h, res.into_body().collect().await.unwrap().to_bytes().to_vec())
}

#[sqlx::test]
async fn the_shell_is_revalidated_by_etag_and_only_the_font_is_kept(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("kb-static-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["index.html", "app.js", "style.css", "sw.js", "face.woff2"] {
        std::fs::write(dir.join(name), format!("one {name}")).unwrap();
    }
    let app = app(pool, &dir);
    for path in ["/", "/app.js", "/app.js?v=abc", "/style.css", "/sw.js"] {
        let (status, h, body) = get(&app, "GET", path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(h["cache-control"], "no-cache", "{path}");
        assert!(h.get("last-modified").is_none(), "{path}: a date lets a browser guess how long to keep it");
        let tag = h["etag"].to_str().unwrap().to_string();
        assert!(!body.is_empty() && h.get("content-security-policy").is_some(), "{path}");
        let (status, h, body) = get(&app, "GET", path, &[("if-none-match", &tag)]).await;
        assert_eq!((status, body.len()), (StatusCode::NOT_MODIFIED, 0), "{path}");
        assert_eq!(h["etag"].to_str().unwrap(), tag);
        let (status, h, body) = get(&app, "HEAD", path, &[]).await;
        assert_eq!((status, h["etag"].to_str().unwrap(), body.len()), (StatusCode::OK, tag.as_str(), 0), "{path}");
    }
    // A browser holding the old file only has its date: it must still get the new bytes.
    let (status, _, body) = get(&app, "GET", "/app.js", &[("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT")]).await;
    assert_eq!((status, body), (StatusCode::OK, b"one app.js".to_vec()));
    let tag = get(&app, "GET", "/app.js", &[]).await.1["etag"].to_str().unwrap().to_string();
    std::fs::write(dir.join("app.js"), "two app.js").unwrap();
    let (status, _, body) = get(&app, "GET", "/app.js", &[("if-none-match", &tag)]).await;
    assert_eq!((status, body), (StatusCode::OK, b"two app.js".to_vec()));
    assert_eq!(get(&app, "GET", "/face.woff2", &[]).await.1["cache-control"], "public, max-age=31536000, immutable");
    assert_eq!(get(&app, "GET", "/missing.js", &[]).await.0, StatusCode::NOT_FOUND);
    std::fs::remove_dir_all(&dir).ok();
}
