//! Scoped keys: per-service and per-person credentials, read vs write, X-Who that a phone cannot forge.
//! With no keys configured nothing changes (the rest of the suite covers that).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::keys::{KeyRing, Scope};
use kitchen_brain::{router_with_keys, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const MASTER: &str = "household-master-key-0001";
const SPEC: &str = "ha-read=read=ha-read-key-0123456789\nkern=write=kern-write-key-0123456789;cody-phone=person=cody-phone-key-0123456789";

fn app(pool: PgPool, master: Option<&str>) -> Router {
    let cfg = Config { default_list: "Fred Meyer".into(), web_dir: "web/dist".into(), api_key: master.map(str::to_string), kern_origin: None, kroger: None };
    router_with_keys(pool, cfg, KeyRing::parse(SPEC).unwrap())
}

async fn send(app: &Router, key: Option<&str>, who: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    if let Some(k) = key {
        req = req.header("x-api-key", k);
    }
    if !who.is_empty() {
        req = req.header("x-who", who);
    }
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[test]
fn spec_parsing_refuses_weak_or_ambiguous_entries() {
    let ring = KeyRing::parse(SPEC).unwrap();
    assert_eq!(ring.names(), [("ha-read", Scope::Read), ("kern", Scope::Write), ("cody-phone", Scope::Person)]);
    assert!(KeyRing::parse("").unwrap().is_empty());
    for bad in [
        "a=read=short",
        "a=admin=long-enough-key-0123456",
        "a b=read=long-enough-key-0123456",
        "a=read",
        "a=read=long-enough-key-0123456;a=write=other-long-enough-key-01",
        "a=read=long-enough-key-0123456;b=write=long-enough-key-0123456",
    ] {
        assert!(KeyRing::parse(bad).is_err(), "{bad}");
    }
    assert!(!format!("{:?}", ring).contains("ha-read-key"), "debug output never shows a key");
}

#[sqlx::test]
async fn read_key_reads_and_cannot_write(pool: PgPool) {
    let app = app(pool, Some(MASTER));
    let k = Some("ha-read-key-0123456789");
    assert_eq!(send(&app, k, "", "GET", "/api/v1/lists", None).await.0, StatusCode::OK);
    assert_eq!(send(&app, k, "", "POST", "/api/v1/voice/list", Some(json!({ "item": "x" }))).await.0, StatusCode::OK);
    assert_eq!(send(&app, k, "", "POST", "/api/v1/voice/running-low", Some(json!({}))).await.0, StatusCode::OK);
    for (m, p) in [
        ("POST", "/api/v1/voice/add"),
        ("POST", "/api/v1/voice/have"),
        ("POST", "/api/v1/voice/clear"),
        ("DELETE", "/api/v1/shopping"),
        ("POST", "/api/v1/inventory"),
    ] {
        let (s, v) = send(&app, k, "", m, p, Some(json!({ "item": "oat milk" }))).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m} {p}");
        assert_eq!(v["detail"], "this key can only read");
    }
    let (_, shopping) = send(&app, Some(MASTER), "", "GET", "/api/v1/shopping", None).await;
    assert!(!shopping.to_string().contains("oat milk"), "the refused write left nothing behind");
}

#[sqlx::test]
async fn unknown_or_missing_keys_are_refused_even_with_scoped_keys(pool: PgPool) {
    let app = app(pool, Some(MASTER));
    for k in [None, Some("nope"), Some(""), Some("ha-read-key-012345678")] {
        assert_eq!(send(&app, k, "", "GET", "/api/v1/lists", None).await.0, StatusCode::UNAUTHORIZED, "{k:?}");
    }
    assert_eq!(send(&app, Some(MASTER), "", "GET", "/api/v1/lists", None).await.0, StatusCode::OK, "household key keeps working");
    assert_eq!(send(&app, None, "", "GET", "/healthz", None).await.0, StatusCode::OK);
}

#[sqlx::test]
async fn person_key_forces_who_and_service_key_keeps_it(pool: PgPool) {
    let app = app(pool.clone(), Some(MASTER));
    let who = |pool: PgPool| async move {
        sqlx::query_scalar::<_, String>("SELECT who FROM item_events ORDER BY at DESC LIMIT 1").fetch_one(&pool).await.unwrap_or_default()
    };
    // A phone with its own key claims to be someone else: the key wins.
    let (s, _) = send(&app, Some("cody-phone-key-0123456789"), "partner", "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(who(pool.clone()).await, "cody-phone");
    // Kern is a service key: it names the person it acts for.
    let (s, _) = send(&app, Some("kern-write-key-0123456789"), "Partner", "POST", "/api/v1/voice/add", Some(json!({ "item": "oat milk" }))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(who(pool.clone()).await, "Partner");
}

#[sqlx::test]
async fn scoped_keys_only_still_require_a_key_when_there_is_no_household_key(pool: PgPool) {
    let app = app(pool, None);
    assert_eq!(send(&app, None, "", "GET", "/api/v1/lists", None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(send(&app, Some("kern-write-key-0123456789"), "", "GET", "/api/v1/lists", None).await.0, StatusCode::OK);
}
