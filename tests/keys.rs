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
    let cfg = Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: master.map(str::to_string),
        kern_origin: None,
        kroger: None,
        tz: kitchen_brain::DEFAULT_TZ.into(),
    };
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

// ---- Kern's key (review KB-1): the contract's `/inventory` route with each scope ----

const KERN_WRITE: &str = "kern-write-key-0123456789";
const PHONE: &str = "cody-phone-key-0123456789";
const READ: &str = "ha-read-key-0123456789";

async fn last_who(pool: &PgPool) -> String {
    sqlx::query_scalar::<_, String>("SELECT who FROM item_events ORDER BY at DESC, id DESC LIMIT 1").fetch_one(pool).await.unwrap_or_default()
}

#[sqlx::test]
async fn kern_write_key_keeps_the_person_it_names(pool: PgPool) {
    let app = app(pool.clone(), Some(MASTER));
    let body = json!({ "requestId": "keys-kern-out-0001", "action": "out", "item": "oat milk" });
    let (s, v) = send(&app, Some(KERN_WRITE), "Cody", "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "applied");
    assert_eq!(last_who(&pool).await, "Cody", "a write key stores the person Kern named in X-Who");
}

#[sqlx::test]
async fn a_person_key_overrides_the_who_kern_sends(pool: PgPool) {
    // The wrong key for Kern: every write is stored as the key's own name. This test pins the behaviour that
    // docs/OWNER-STEPS.md warns about ("Kern's key must be scope write").
    let app = app(pool.clone(), Some(MASTER));
    let body = json!({ "requestId": "keys-person-out-0001", "action": "out", "item": "oat milk" });
    let (s, _) = send(&app, Some(PHONE), "Cody", "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(last_who(&pool).await, "cody-phone", "the key's name wins over X-Who");
}

#[sqlx::test]
async fn a_read_key_may_look_and_ask_but_gets_the_contract_error_on_writes(pool: PgPool) {
    let app = app(pool.clone(), Some(MASTER));
    // A write to make something to look up.
    let body = json!({ "requestId": "keys-seed-out-0001", "action": "out", "item": "oat milk" });
    assert_eq!(send(&app, Some(KERN_WRITE), "Cody", "POST", "/api/v1/inventory", Some(body)).await.0, StatusCode::OK);

    let (s, v) = send(&app, Some(READ), "", "GET", "/api/v1/inventory?item=oat%20milk", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "found");
    for path in ["/api/v1/voice/list", "/api/v1/voice/check", "/api/v1/voice/running-low"] {
        let (s, v) = send(&app, Some(READ), "", "POST", path, Some(json!({ "item": "oat milk" }))).await;
        assert_eq!(s, StatusCode::OK, "{path}: {v}");
    }

    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM item_events").fetch_one(&pool).await.unwrap();
    let body = json!({ "requestId": "keys-read-out-0001", "action": "out", "item": "paper towels" });
    let (s, v) = send(&app, Some(READ), "Cody", "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The contract's Error shape: exactly {"detail": string}.
    assert_eq!(v.as_object().map(|o| o.len()), Some(1), "{v}");
    assert_eq!(v["detail"], "this key can only read");
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM item_events").fetch_one(&pool).await.unwrap();
    assert_eq!(before, after, "the refused write changed nothing");
}

/// S1: the export is the whole database, with who did what. A `read` key is for looking at the lists, so it
/// cannot fetch it; the household, `write` and `person` keys can.
#[sqlx::test]
async fn a_read_key_cannot_download_the_export(pool: PgPool) {
    let app = app(pool, Some(MASTER));
    let (s, v) = send(&app, Some("ha-read-key-0123456789"), "", "GET", "/api/v1/export", None).await;
    assert_eq!((s, v["detail"].as_str()), (StatusCode::FORBIDDEN, Some("this key can only read")));
    // Still allowed for a read key: ordinary lists and stock.
    assert_eq!(send(&app, Some("ha-read-key-0123456789"), "", "GET", "/api/v1/stock", None).await.0, StatusCode::OK);
    for key in [MASTER, "kern-write-key-0123456789", "cody-phone-key-0123456789"] {
        let (s, v) = send(&app, Some(key), "Cody", "GET", "/api/v1/export", None).await;
        assert_eq!(s, StatusCode::OK, "{key}");
        assert!(v.is_object() || v.is_array());
    }
    assert!(!kitchen_brain::keys::is_read_request(&axum::http::Method::GET, "/api/v1/export"));
}
