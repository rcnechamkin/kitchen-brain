//! Two phones (and Kern) acting at once, requests cut off half way, and replays: the server's side of
//! the offline-first app. Each test drives the real router against its own database. The invariants
//! after every race are the ones AGENTS.md states: an item is OUT exactly when it has an unbought line,
//! history is not doubled by repeats, and nothing answers 5xx.

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const KEY: &str = "race-key-123";

fn app(pool: PgPool) -> Router {
    router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: Some(KEY.into()),
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    )
}

async fn call(app: &Router, who: &str, method: &str, path: impl AsRef<str>, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path.as_ref()).header("content-type", "application/json").header("x-who", who).header("x-api-key", KEY);
    let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn main_list(app: &Router) -> String {
    let (_, lists) = call(app, "", "GET", "/api/v1/lists", None).await;
    lists[0]["id"].as_str().unwrap().to_string()
}

async fn item_id(app: &Router, name: &str) -> String {
    let (_, found) = call(app, "", "GET", &format!("/api/v1/inventory?item={}", name.replace(' ', "%20")), None).await;
    found["item"]["id"].as_str().unwrap_or_else(|| panic!("no item {name}: {found}")).to_string()
}

/// Puts the item on the main list as a phone would, and returns the new line's id.
async fn list_it(app: &Router, who: &str, name: &str) -> String {
    let list = main_list(app).await;
    let (status, added) = call(app, who, "POST", format!("/api/v1/lists/{list}/items"), Some(json!({ "item": name }))).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    added["item"]["id"].as_str().unwrap().to_string()
}

async fn kinds(app: &Router, name: &str) -> Vec<String> {
    let (_, events) = call(app, "", "GET", "/api/v1/events?limit=5000", None).await;
    let mut out: Vec<String> = events.as_array().unwrap().iter().filter(|e| e["name"] == name).map(|e| e["kind"].as_str().unwrap().to_string()).collect();
    out.reverse();
    out
}

/// The rules that must hold whatever order two phones' requests arrived in.
async fn invariants(pool: &PgPool, when: &str) {
    let out_but_unlisted: Vec<String> = sqlx::query_scalar(
        "SELECT i.name FROM items i WHERE i.stock_state = 'OUT' AND NOT EXISTS (SELECT 1 FROM list_entries e WHERE e.item_id = i.id AND NOT e.checked)",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(out_but_unlisted.is_empty(), "{when}: Out but on no list: {out_but_unlisted:?}");
    let listed_but_not_out: Vec<String> = sqlx::query_scalar(
        "SELECT i.name FROM items i WHERE i.stock_state <> 'OUT' AND EXISTS (SELECT 1 FROM list_entries e WHERE e.item_id = i.id AND NOT e.checked)",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(listed_but_not_out.is_empty(), "{when}: on a list but not Out: {listed_but_not_out:?}");
    let twins: Vec<String> = sqlx::query_scalar(
        "SELECT i.name FROM list_entries e JOIN items i ON i.id = e.item_id GROUP BY i.name, e.list_id HAVING count(*) FILTER (WHERE NOT e.checked) > 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(twins.is_empty(), "{when}: two open lines for one item on one list: {twins:?}");
}

const ITEMS: [&str; 8] = ["Eggs", "Milk", "Bread", "Butter", "Oat Milk", "Paper Towels", "Peanut Butter", "Olive Oil"];

#[sqlx::test]
async fn two_phones_tick_the_same_line_at_once(pool: PgPool) {
    let app = app(pool.clone());
    for name in ITEMS {
        let line = list_it(&app, "Cody", name).await;
        let path = format!("/api/v1/entries/{line}");
        let (a, b) = tokio::join!(
            call(&app, "Cody", "PATCH", path.clone(), Some(json!({ "checked": true }))),
            call(&app, "Sam", "PATCH", path.clone(), Some(json!({ "checked": true }))),
        );
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{name}");
        assert_eq!(kinds(&app, name).await, vec!["BOUGHT"], "{name}: one purchase, however many phones ticked");
    }
    invariants(&pool, "after the ticks").await;
}

#[sqlx::test]
async fn one_phone_ticks_while_the_other_marks_out(pool: PgPool) {
    let app = app(pool.clone());
    for (n, name) in ITEMS.iter().enumerate() {
        let line = list_it(&app, "Cody", name).await;
        let id = item_id(&app, name).await;
        // Cody ticks it in the store; Sam's phone, a little behind, taps Out in the Pantry.
        let tick = call(&app, "Cody", "PATCH", format!("/api/v1/entries/{line}"), Some(json!({ "checked": true })));
        let out = call(&app, "Sam", "POST", format!("/api/v1/stock/{id}"), Some(json!({ "state": "OUT" })));
        let (a, b) = if n % 2 == 0 {
            tokio::join!(tick, out)
        } else {
            let (b, a) = tokio::join!(out, tick);
            (a, b)
        };
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{name}: {a:?} {b:?}");
        invariants(&pool, name).await;
        let k = kinds(&app, name).await;
        assert!(k.iter().filter(|k| *k == "BOUGHT").count() <= 1, "{name}: {k:?}");
    }
}

#[sqlx::test]
async fn one_phone_ticks_while_the_other_takes_the_line_off(pool: PgPool) {
    let app = app(pool.clone());
    for name in ITEMS {
        let line = list_it(&app, "Cody", name).await;
        let path = format!("/api/v1/entries/{line}");
        let (a, b) = tokio::join!(call(&app, "Cody", "PATCH", path.clone(), Some(json!({ "checked": true }))), call(&app, "Sam", "DELETE", path.clone(), None));
        assert_eq!(b.0, StatusCode::OK, "{name}: the delete");
        assert!(a.0 == StatusCode::OK || a.0 == StatusCode::NOT_FOUND, "{name}: the tick said {}", a.0);
        invariants(&pool, name).await;
    }
}

#[sqlx::test]
async fn the_same_thing_added_from_two_phones_and_by_voice_is_one_line(pool: PgPool) {
    let app = app(pool.clone());
    let list = main_list(&app).await;
    for name in ITEMS {
        let add = |who: &'static str| call(&app, who, "POST", format!("/api/v1/lists/{list}/items"), Some(json!({ "item": name })));
        let voice = call(&app, "", "POST", "/api/v1/voice/add", Some(json!({ "item": name.to_lowercase() })));
        let (a, b, c) = tokio::join!(add("Cody"), add("Sam"), voice);
        assert_eq!((a.0, b.0, c.0), (StatusCode::OK, StatusCode::OK, StatusCode::OK), "{name}");
        assert_eq!(kinds(&app, name).await, vec!["OUT"], "{name}: one run-out, not three");
    }
    invariants(&pool, "after the adds").await;
}

/// A request cut off at any moment (the phone went into a tunnel) leaves nothing half done,
/// and the retry with the same id applies it exactly once.
#[sqlx::test]
async fn a_request_cut_off_anywhere_is_applied_once_by_its_retry(pool: PgPool) {
    let app = app(pool.clone());
    for (n, name) in ITEMS.iter().enumerate() {
        let body = json!({ "requestId": format!("cut-off-{n:04}"), "action": "out", "item": name });
        let cut = Duration::from_micros([0, 150, 400, 900, 2_000, 4_000, 8_000, 16_000][n]);
        let _ = tokio::time::timeout(cut, call(&app, "Kern", "POST", "/api/v1/inventory", Some(body.clone()))).await;
        let (status, reply) = call(&app, "Kern", "POST", "/api/v1/inventory", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{name}: {reply}");
        assert_eq!(reply["outcome"], "applied", "{name}");
        assert_eq!(kinds(&app, name).await, vec!["OUT"], "{name}: exactly one history row after cut-off at {cut:?}");
        let (_, third) =
            call(&app, "Kern", "POST", "/api/v1/inventory", Some(json!({ "requestId": format!("cut-off-{n:04}"), "action": "out", "item": name }))).await;
        assert_eq!(third["replayed"], true, "{name}");
    }
    invariants(&pool, "after the cut-offs").await;
}

#[sqlx::test]
async fn kern_removes_a_line_while_a_phone_ticks_it(pool: PgPool) {
    let app = app(pool.clone());
    for (n, name) in ITEMS.iter().enumerate() {
        let line = list_it(&app, "Cody", name).await;
        let tick = call(&app, "Cody", "PATCH", format!("/api/v1/entries/{line}"), Some(json!({ "checked": true })));
        let remove = call(&app, "Kern", "POST", "/api/v1/lists/main/remove", Some(json!({ "requestId": format!("race-rm-{n:04}"), "items": [name] })));
        let (a, b) = tokio::join!(tick, remove);
        assert!(a.0 == StatusCode::OK || a.0 == StatusCode::NOT_FOUND, "{name}: tick {}", a.0);
        assert_eq!(b.0, StatusCode::OK, "{name}: remove {:?}", b.1);
        invariants(&pool, name).await;
        let k = kinds(&app, name).await;
        assert!(k.iter().filter(|k| *k == "BOUGHT").count() <= 1, "{name}: {k:?}");
    }
}

#[sqlx::test]
async fn one_request_id_two_different_bodies_at_once_is_one_winner_and_one_conflict(pool: PgPool) {
    let app = app(pool.clone());
    for n in 0..4 {
        let rid = format!("clash-{n:04}");
        let out = json!({ "requestId": rid, "action": "out", "item": "eggs" });
        let bought = json!({ "requestId": rid, "action": "bought", "item": "eggs" });
        let (a, b) = tokio::join!(call(&app, "Kern", "POST", "/api/v1/inventory", Some(out)), call(&app, "Kern", "POST", "/api/v1/inventory", Some(bought)));
        let mut got = [a.0, b.0];
        got.sort();
        assert_eq!(got, [StatusCode::OK, StatusCode::CONFLICT], "{n}: {a:?} {b:?}");
        invariants(&pool, "after the clash").await;
    }
}

/// An offline phone replaying its queue after a lost answer: repeats are no-ops.
#[sqlx::test]
async fn replayed_ticks_add_no_history(pool: PgPool) {
    let app = app(pool.clone());
    let line = list_it(&app, "Cody", "Eggs").await;
    let path = format!("/api/v1/entries/{line}");
    for _ in 0..3 {
        let (status, _) = call(&app, "Cody", "PATCH", path.clone(), Some(json!({ "checked": true }))).await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(kinds(&app, "Eggs").await, vec!["BOUGHT"]);
    for _ in 0..2 {
        call(&app, "Cody", "PATCH", path.clone(), Some(json!({ "checked": false }))).await;
    }
    assert_eq!(kinds(&app, "Eggs").await, vec!["OUT"], "an un-tick is an undo, however often it is replayed");
    invariants(&pool, "after the replays").await;
}

/// Removing a line twice (a replayed delete, or the other phone got there first) is fine.
#[sqlx::test]
async fn replayed_deletes_are_quiet(pool: PgPool) {
    let app = app(pool.clone());
    let line = list_it(&app, "Cody", "Eggs").await;
    let path = format!("/api/v1/entries/{line}");
    for _ in 0..3 {
        let (status, _) = call(&app, "Sam", "DELETE", path.clone(), None).await;
        assert_eq!(status, StatusCode::OK);
    }
    assert!(kinds(&app, "Eggs").await.is_empty(), "removed straight after adding is an undo: no history");
    invariants(&pool, "after the deletes").await;
}

/// A thing the catalog has never heard of, said by two phones in the same instant: the second must not fail on the
/// unique name, it must land on the line the first made.
#[sqlx::test]
async fn a_brand_new_thing_added_by_two_phones_at_once_is_one_item_and_one_line(pool: PgPool) {
    let app = app(pool.clone());
    let list = main_list(&app).await;
    for n in 0..6 {
        let name = format!("Zorblax Tonic {n}");
        let add = |who: &'static str| call(&app, who, "POST", format!("/api/v1/lists/{list}/items"), Some(json!({ "item": name })));
        let (a, b) = tokio::join!(add("Cody"), add("Sam"));
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{name}: {a:?} {b:?}");
        let (items,): (i64,) = sqlx::query_as("SELECT count(*) FROM items WHERE name_key = lower($1)").bind(&name).fetch_one(&pool).await.unwrap();
        assert_eq!(items, 1, "{name}");
    }
    invariants(&pool, "after the new things").await;
}

/// A receipt takes the item's turn first and its list line second. Whatever else buys the item has to do it in the same
/// order: the other way round the two wait for each other and Postgres ends one of them (the phone sees an error).
#[sqlx::test]
async fn a_purchase_and_a_receipt_for_the_same_line_never_deadlock(pool: PgPool) {
    let app = app(pool.clone());
    for (name, how) in [("Eggs", "tick"), ("Milk", "bought"), ("Bread", "delete"), ("Butter", "untick"), ("Oat Milk", "have")] {
        let line = list_it(&app, "Cody", name).await;
        let item = item_id(&app, name).await;
        if how == "untick" {
            call(&app, "Cody", "PATCH", format!("/api/v1/entries/{line}"), Some(json!({ "checked": true }))).await;
        }
        // The receipt, step 1: the item's turn (store::lock_item).
        let mut receipt = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 33))").bind(&item).execute(&mut *receipt).await.unwrap();
        let phone = {
            let app = app.clone();
            let (method, path, body) = match how {
                "tick" => ("PATCH", format!("/api/v1/entries/{line}"), Some(json!({ "checked": true }))),
                "untick" => ("PATCH", format!("/api/v1/entries/{line}"), Some(json!({ "checked": false }))),
                "delete" => ("DELETE", format!("/api/v1/entries/{line}"), None),
                "have" => ("POST", format!("/api/v1/stock/{item}"), Some(json!({ "state": "STOCKED" }))),
                _ => ("POST", format!("/api/v1/stock/{item}"), Some(json!({ "state": "BOUGHT" }))),
            };
            tokio::spawn(async move { call(&app, "Sam", method, path, body).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        // Step 2: it ticks the line.
        let ticked = sqlx::query("UPDATE list_entries SET checked = TRUE, checked_at = now() WHERE id = $1::uuid").bind(&line).execute(&mut *receipt).await;
        assert!(ticked.is_ok(), "{name} ({how}): the receipt was ended by a deadlock: {ticked:?}");
        receipt.commit().await.unwrap();
        let (status, body) = phone.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{name} ({how}): {body}");
    }
}
