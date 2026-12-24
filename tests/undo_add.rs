//! `POST /api/v1/inventory/undo`: another program's add is taken back by its request id, and only while the line is
//! exactly as that add left it. A line that was there before, or that anyone touched since, is never removed.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

fn app(pool: PgPool) -> Router {
    router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: None,
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    )
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", "Cody");
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn add(app: &Router, rid: &str, item: &str) -> Value {
    let (s, v) = call(app, "POST", "/api/v1/inventory", Some(json!({ "requestId": rid, "action": "out", "item": item, "create": true }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "applied", "{v}");
    v
}

async fn undo(app: &Router, rid: &str, of: &str) -> Value {
    let (s, v) = call(app, "POST", "/api/v1/inventory/undo", Some(json!({ "requestId": rid, "of": of }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v
}

async fn lines(app: &Router) -> Vec<Value> {
    let (_, v) = call(app, "GET", "/api/v1/lists", None).await;
    let id = v.as_array().unwrap().iter().find(|l| l["name"] == "Fred Meyer").unwrap()["id"].as_str().unwrap().to_string();
    let (_, l) = call(app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    l["items"].as_array().unwrap().clone()
}

async fn line(app: &Router, name: &str) -> Option<Value> {
    lines(app).await.into_iter().find(|i| i["name"] == name)
}

async fn state(app: &Router, name: &str) -> String {
    let (_, v) = call(app, "GET", &format!("/api/v1/inventory?item={}", name.replace(' ', "%20")), None).await;
    v["item"]["state"].as_str().unwrap().to_string()
}

#[sqlx::test]
async fn a_new_line_comes_off_once_and_the_pantry_goes_back(pool: PgPool) {
    let app = app(pool);
    let made = add(&app, "undo-add-0001", "Quibblefruit").await;
    assert_eq!(made["line"], "added");
    let first = undo(&app, "undo-req-0001", "undo-add-0001").await;
    assert_eq!(first["outcome"], "undone", "{first}");
    assert_eq!(first["item"], "Quibblefruit");
    assert!(line(&app, "Quibblefruit").await.is_none());
    assert_eq!(state(&app, "Quibblefruit").await, "UNKNOWN", "what it was before the add");
    let again = undo(&app, "undo-req-0001", "undo-add-0001").await;
    assert_eq!((again["outcome"].clone(), again["replayed"].clone()), (json!("undone"), json!(true)));
    assert_eq!(undo(&app, "undo-req-0002", "undo-add-0001").await["outcome"], "gone");
    assert_eq!(undo(&app, "undo-req-0003", "never-made-0001").await["outcome"], "gone");
}

#[sqlx::test]
async fn a_line_that_was_already_there_is_never_removed(pool: PgPool) {
    let app = app(pool);
    assert_eq!(add(&app, "undo-add-0001", "Quibblefruit").await["line"], "added");
    let second = add(&app, "undo-add-0002", "Quibblefruit").await;
    assert_eq!(second["line"], "already", "{second}");
    assert_eq!(undo(&app, "undo-req-0001", "undo-add-0002").await["outcome"], "gone");
    assert!(line(&app, "Quibblefruit").await.is_some());
    // And the first add is no longer "as it was left": someone asked for it again.
    assert_eq!(undo(&app, "undo-req-0002", "undo-add-0001").await["outcome"], "changed");
    assert!(line(&app, "Quibblefruit").await.is_some());
}

#[sqlx::test]
async fn a_line_from_the_cart_is_ticked_again_not_deleted(pool: PgPool) {
    let app = app(pool);
    add(&app, "undo-add-0001", "Quibblefruit").await;
    let id = line(&app, "Quibblefruit").await.unwrap()["id"].as_str().unwrap().to_string();
    let (s, _) = call(&app, "PATCH", &format!("/api/v1/entries/{id}"), Some(json!({ "checked": true }))).await;
    assert!(s.is_success());
    let again = add(&app, "undo-add-0002", "Quibblefruit").await;
    assert_eq!(again["line"], "unchecked");
    assert_eq!(undo(&app, "undo-req-0001", "undo-add-0002").await["outcome"], "undone");
    let back = line(&app, "Quibblefruit").await.expect("still on the list");
    assert_eq!(back["checked"], true);
    assert_eq!(back["checkedBy"], "Cody");
    assert_eq!(state(&app, "Quibblefruit").await, "STOCKED", "bought, as before the add");
}

#[sqlx::test]
async fn an_edit_or_a_tick_since_leaves_it_alone(pool: PgPool) {
    let app = app(pool);
    for (i, change) in [json!({ "quantity": 3 }), json!({ "checked": true }), json!({ "note": "the big ones" })].into_iter().enumerate() {
        let name = ["Borogove", "Snarkroot", "Jubjub"][i].to_string();
        add(&app, &format!("undo-add-000{i}"), &name).await;
        let id = line(&app, &name).await.unwrap()["id"].as_str().unwrap().to_string();
        let (s, v) = call(&app, "PATCH", &format!("/api/v1/entries/{id}"), Some(change.clone())).await;
        assert!(s.is_success(), "{v}");
        assert_eq!(undo(&app, &format!("undo-req-000{i}"), &format!("undo-add-000{i}")).await["outcome"], "changed", "{change}");
        assert!(line(&app, &name).await.is_some(), "{change}");
    }
}

#[sqlx::test]
async fn after_ten_minutes_it_is_too_late(pool: PgPool) {
    let app = app(pool.clone());
    add(&app, "undo-add-0001", "Quibblefruit").await;
    sqlx::query("UPDATE applied_requests SET at = now() - interval '11 minutes'").execute(&pool).await.unwrap();
    assert_eq!(undo(&app, "undo-req-0001", "undo-add-0001").await["outcome"], "expired");
    assert!(line(&app, "Quibblefruit").await.is_some());
}

/// Two undos and a second phone's tick at once: the line is removed at most once, and a tick that won is kept.
#[sqlx::test]
async fn races_never_remove_what_someone_just_bought(pool: PgPool) {
    let app = app(pool);
    for i in 0..8 {
        let name = ["Mimsy", "Vorpal", "Tulgey", "Frumious", "Galumph", "Chortle", "Brillig", "Manxome"][i].to_string();
        add(&app, &format!("undo-add-000{i}"), &name).await;
        let id = line(&app, &name).await.unwrap()["id"].as_str().unwrap().to_string();
        let path = format!("/api/v1/entries/{id}");
        let (of, a, b) = (format!("undo-add-000{i}"), format!("undo-req-a-{i}"), format!("undo-req-b-{i}"));
        let (first, second, tick) = tokio::join!(undo(&app, &a, &of), undo(&app, &b, &of), call(&app, "PATCH", &path, Some(json!({ "checked": true }))));
        let undone = [&first, &second].iter().filter(|v| v["outcome"] == "undone").count();
        assert!(undone <= 1, "{first} {second}");
        match line(&app, &name).await {
            Some(l) => assert!(undone == 0 && l["checked"] == true && tick.0.is_success(), "{first} {second} {l}"),
            None => assert_eq!(undone, 1, "{first} {second} {tick:?}"),
        }
    }
}

/// An add that arrives while an undo holds the line waits its turn and lands, instead of failing with the line gone.
#[sqlx::test]
async fn an_add_that_arrives_during_an_undo_is_kept(pool: PgPool) {
    let app = app(pool.clone());
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    let list = lists.as_array().unwrap().iter().find(|l| l["name"] == "Fred Meyer").unwrap()["id"].as_str().unwrap().to_string();
    call(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "held-add-0001", "action": "out", "item": "Quince", "create": true }))).await;
    // What undo_add_request holds: the item's lock, then the line.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended(item_id::text, 33)) FROM list_entries").execute(&mut *tx).await.unwrap();
    sqlx::query("SELECT 1 FROM list_entries FOR UPDATE").execute(&mut *tx).await.unwrap();
    let (a2, path) = (app.clone(), format!("/api/v1/lists/{list}/items"));
    let add = tokio::spawn(async move { call(&a2, "POST", &path, Some(json!({ "item": "Quince" }))).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    sqlx::query("DELETE FROM list_entries").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, said) = add.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{said}");
    let (_, now) = call(&app, "GET", &format!("/api/v1/lists/{list}"), None).await;
    assert_eq!(now["items"].as_array().unwrap().len(), 1, "add said {said}; list is empty");
}
