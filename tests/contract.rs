//! The Kern <-> Kitchen Brain contract (docs/contract/kern-kb.v1.json) against the real router.
//! Fails if a reply drifts from the contract's shapes (a field added, dropped or retyped, a status
//! changed), if the contract's own examples stop matching its shapes, or if the file changes without
//! the pin below (Kern pins the same hash, so a change here must be copied to Kern).

#[path = "common/contract.rs"]
mod contract;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use contract::{hash_of, Contract};
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const TEXT: &str = include_str!("../docs/contract/kern-kb.v1.json");
/// Update this and Kern's CONTRACT_HASH (services/kern-core/tests/kitchen_contract.rs) with the file.
const CONTRACT_HASH: &str = "91fee1745df189d5";
const KEY: &str = "contract-key-123";

fn app(pool: PgPool, key: Option<&str>) -> Router {
    router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: key.map(Into::into),
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    )
}

async fn send(app: &Router, req: &Value) -> (StatusCode, Value) {
    let method = req["method"].as_str().unwrap();
    let mut uri = req["path"].as_str().unwrap().to_string();
    if let Some(q) = req["query"].as_object() {
        let pairs: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", v.as_str().unwrap().replace(' ', "%20"))).collect();
        uri = format!("{uri}?{}", pairs.join("&"));
    }
    let mut b = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("x-who", "Kern");
    if req["key"] != false {
        b = b.header("x-api-key", KEY);
    }
    let body = req.get("body").map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
    let res = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[test]
fn the_contract_file_is_pinned() {
    assert_eq!(
        hash_of(TEXT),
        CONTRACT_HASH,
        "docs/contract/kern-kb.v1.json changed: update CONTRACT_HASH here and in Kern's kitchen_contract.rs, and copy the file to Kern"
    );
}

#[test]
fn the_examples_match_their_own_shapes() {
    let c = Contract::load(TEXT);
    let mut checked = 0;
    for case in c.cases() {
        if case["setup"] == true {
            continue;
        }
        let shape = Value::String(format!("${}", case["response"].as_str().expect("a response shape")));
        let errs = c.check(&shape, &case["example"]);
        assert!(errs.is_empty(), "{}: example breaks its shape: {errs:?}", case["id"]);
        // A request body that is described must match its description too.
        if let Some(bs) = case["request"].get("bodyShape") {
            let errs = c.check(bs, &case["request"]["body"]);
            assert!(errs.is_empty(), "{}: request body breaks bodyShape: {errs:?}", case["id"]);
        }
        checked += 1;
    }
    assert!(checked >= 25);
}

/// Every case, in order, against the real router with a key set and a seeded catalog.
#[sqlx::test]
async fn the_real_router_answers_as_the_contract_says(pool: PgPool) {
    let c = Contract::load(TEXT);
    let app = app(pool, Some(KEY));
    for case in c.cases() {
        let id = case["id"].as_str().unwrap();
        let (status, body) = send(&app, &case["request"]).await;
        assert_eq!(status.as_u16() as u64, case["status"].as_u64().unwrap(), "{id}: status ({body})");
        if case["setup"] == true {
            continue;
        }
        let errs = c.check(&Value::String(format!("${}", case["response"].as_str().unwrap())), &body);
        assert!(errs.is_empty(), "{id}: reply drifted from the contract: {errs:?}\n{body}");
        let errs = c.check_expect(case, &body);
        assert!(errs.is_empty(), "{id}: {errs:?}\n{body}");
    }
}

/// With no key configured the API is open (the phones and a household without the key), and the shapes are the same.
#[sqlx::test]
async fn without_a_key_the_same_calls_work_and_nothing_is_refused(pool: PgPool) {
    let app = app(pool, None);
    let c = Contract::load(TEXT);
    for id in ["inventory.look.found", "inventory.out.applied", "list.get.main", "recipes.makeable"] {
        let case = c.case(id);
        let mut req = case["request"].clone();
        req["key"] = json!(false);
        let (status, body) = send(&app, &req).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
        let errs = c.check(&Value::String(format!("${}", case["response"].as_str().unwrap())), &body);
        assert!(errs.is_empty(), "{id}: {errs:?}");
    }
}

/// A wrong key is refused the same as none, on every contract route.
#[sqlx::test]
async fn a_wrong_key_is_refused_everywhere(pool: PgPool) {
    let app = app(pool, Some(KEY));
    let c = Contract::load(TEXT);
    for case in c.cases().iter().filter(|c| c["setup"] != true && c["request"]["key"] == false) {
        let mut req = case["request"].clone();
        req["key"] = json!(true);
        let r = Request::builder()
            .method(req["method"].as_str().unwrap())
            .uri(req["path"].as_str().unwrap())
            .header("content-type", "application/json")
            .header("x-api-key", "not-the-key")
            .header("x-who", "Kern");
        let body = req.get("body").map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty);
        let res = app.clone().oneshot(r.body(body).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{}", case["id"]);
    }
}

/// The checker itself: drift in either direction is caught.
#[test]
fn the_checker_catches_drift() {
    let c = Contract::load(TEXT);
    let good = c.case("inventory.out.applied")["example"].clone();
    assert!(c.check_named("ChangeApplied", &good).is_empty());
    let mut extra = good.clone();
    extra["newField"] = json!(1);
    assert!(!c.check_named("ChangeApplied", &extra).is_empty(), "a field Kern does not know about");
    let mut missing = good.clone();
    missing.as_object_mut().unwrap().remove("replayed");
    assert!(!c.check_named("ChangeApplied", &missing).is_empty(), "a dropped field");
    let mut retyped = good.clone();
    retyped["logged"] = json!("1");
    assert!(!c.check_named("ChangeApplied", &retyped).is_empty(), "a retyped field");
    let mut state = good;
    state["item"]["state"] = json!("PLENTY");
    assert!(!c.check_named("ChangeApplied", &state).is_empty(), "a new stock state");
}
