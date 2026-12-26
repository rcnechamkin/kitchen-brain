//! End-to-end tests through the HTTP router. Each test gets its own fresh
//! database (created and dropped by sqlx), seeded by the real migrations.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

async fn kinds(app: &Router, name: &str) -> Vec<String> {
    let (_, events) = call(app, "GET", "/api/v1/events", None).await;
    let mut out: Vec<String> = events.as_array().unwrap().iter().filter(|e| e["name"] == name).map(|e| e["kind"].as_str().unwrap().to_string()).collect();
    out.reverse(); // oldest first
    out
}

async fn set_checked(app: &Router, entry: &str, on: bool) {
    let (status, _) = call(app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": on }))).await;
    assert_eq!(status, StatusCode::OK);
}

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
    call_as(app, "", method, path, body).await
}

/// As a phone that named itself `who` (and holds the household key, which an app without one ignores).
async fn call_as(app: &Router, who: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    send(app, who, Some(KEY), method, path, body).await
}

/// As something on the network that doesn't have the key.
async fn call_without_key(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    send(app, "", None, method, path, body).await
}

async fn send(app: &Router, who: &str, key: Option<&str>, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", who);
    if let Some(key) = key {
        req = req.header("x-api-key", key);
    }
    let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn state_of(app: &Router, name: &str) -> String {
    let (_, stock) = call(app, "GET", "/api/v1/stock", None).await;
    stock.as_array().unwrap().iter().find(|s| s["name"] == name).unwrap()["state"].as_str().unwrap().to_string()
}

async fn list_id(app: &Router, name: &str) -> String {
    let (_, lists) = call(app, "GET", "/api/v1/lists", None).await;
    lists.as_array().unwrap().iter().find(|l| l["name"] == name).unwrap()["id"].as_str().unwrap().to_string()
}

async fn open_names(app: &Router, list: &str) -> Vec<String> {
    let id = list_id(app, list).await;
    let (_, detail) = call(app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    detail["items"].as_array().unwrap().iter().filter(|i| i["checked"] == false).map(|i| i["name"].as_str().unwrap().to_string()).collect()
}

#[sqlx::test]
async fn catalog_is_seeded(pool: PgPool) {
    let app = app(pool);
    let (status, health) = call(&app, "GET", "/healthz", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(health["items"].as_i64().unwrap() > 500);
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    assert_eq!(lists[0]["name"], "Fred Meyer");
    assert_eq!(lists[1]["name"], "Costco");
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(stock.as_array().unwrap().len(), 63);
}

#[sqlx::test]
async fn out_of_it_then_bought(pool: PgPool) {
    let app = app(pool);
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "UNKNOWN");

    // "Computer, I'm out of dishwasher pods."
    let (status, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "dishwasher pods" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added["result"], "added");
    assert_eq!(added["list"], "Fred Meyer");
    assert_eq!(added["item"]["aisle"], "Cleaning");
    assert_eq!(added["known"], true);
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "OUT");

    // Saying it twice does not duplicate it.
    let (_, again) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "Dishwasher Pods" }))).await;
    assert_eq!(again["result"], "already_on_list");
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Dishwasher Pods"]);

    // Checked off in the store: stocked. Un-checked: out again.
    let entry = added["item"]["id"].as_str().unwrap();
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "STOCKED");
    call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": false }))).await;
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "OUT");

    // Adding something that is sitting checked in the cart puts it back on the list.
    call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": true }))).await;
    let (_, back) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "dishwasher pods" }))).await;
    assert_eq!(back["result"], "added");
    assert_eq!(back["item"]["id"], added["item"]["id"]);
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Dishwasher Pods"]);
}

#[sqlx::test]
async fn pantry_taps_drive_the_list(pool: PgPool) {
    let app = app(pool);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let soap = stock.as_array().unwrap().iter().find(|s| s["name"] == "Hand Soap").unwrap()["id"].as_str().unwrap().to_string();

    let (status, _) = call(&app, "POST", &format!("/api/v1/stock/{soap}"), Some(json!({ "state": "OUT" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state_of(&app, "Hand Soap").await, "OUT");
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Hand Soap"]);

    call(&app, "POST", &format!("/api/v1/stock/{soap}"), Some(json!({ "state": "STOCKED" }))).await;
    assert_eq!(state_of(&app, "Hand Soap").await, "STOCKED");
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
}

#[sqlx::test]
async fn plurals_match_and_unknown_items_are_created(pool: PgPool) {
    let app = app(pool);
    let costco = list_id(&app, "Costco").await;

    let (_, eggs) = call(&app, "POST", &format!("/api/v1/lists/{costco}/items"), Some(json!({ "item": "egg" }))).await;
    assert_eq!(eggs["item"]["name"], "Eggs");
    assert_eq!(eggs["item"]["aisle"], "Dairy");
    assert_eq!(eggs["list"], "Costco");

    let (_, new) = call(&app, "POST", &format!("/api/v1/lists/{costco}/items"), Some(json!({ "item": "birthday  candles" }))).await;
    assert_eq!(new["known"], false);
    assert_eq!(new["item"]["name"], "Birthday candles");
    assert_eq!(new["item"]["aisle"], "Other");
    let (_, names) = call(&app, "GET", "/api/v1/items", None).await;
    assert!(names.as_array().unwrap().iter().any(|n| n == "Birthday candles"));

    // Deleting is idempotent.
    let entry = new["item"]["id"].as_str().unwrap();
    for _ in 0..2 {
        let (status, _) = call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
        assert_eq!(status, StatusCode::OK);
    }
}

#[sqlx::test]
async fn bad_requests_are_rejected(pool: PgPool) {
    let app = app(pool);
    // A store nobody has: misheard, so it goes where it would with no store named.
    let (status, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk", "list": "Nope" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added["list"], "Fred Meyer");
    let (status, _) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "   " }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let missing = "00000000-0000-0000-0000-000000000000";
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/entries/{missing}"), Some(json!({ "checked": true }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "POST", &format!("/api/v1/stock/{missing}"), Some(json!({ "state": "OUT" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn voice_add_honours_the_api_key(pool: PgPool) {
    let app = router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: Some("s3cret".into()),
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    );
    let (status, _) = call_without_key(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn events_follow_real_changes_only(pool: PgPool) {
    let app = app(pool.clone());
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await; // said twice
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT"]);
    sqlx::query("UPDATE item_events SET at = at - interval '1 day'").execute(&pool).await.unwrap(); // shopping is the next day

    let entry = added["item"]["id"].as_str().unwrap();
    set_checked(&app, entry, true).await;
    set_checked(&app, entry, true).await; // replayed tap
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT", "BOUGHT"]);

    set_checked(&app, entry, false).await; // oops, wrong item: the purchase is taken back
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT"]);
    assert_eq!(state_of(&app, "Paper Towels").await, "OUT");
    set_checked(&app, entry, true).await;
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT", "BOUGHT"]);

    let (_, events) = call(&app, "GET", "/api/v1/events?limit=1", None).await;
    assert_eq!(events[0]["source"], "app");
    assert_eq!(events[0]["list"], "Fred Meyer");

    // Pantry correction is logged as HAVE, not as a purchase.
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let soap = stock.as_array().unwrap().iter().find(|s| s["name"] == "Hand Soap").unwrap()["id"].as_str().unwrap().to_string();
    let soap_url = format!("/api/v1/stock/{soap}");
    call(&app, "POST", &soap_url, Some(json!({ "state": "OUT" }))).await;
    sqlx::query("UPDATE item_events SET at = at - interval '1 day'").execute(&pool).await.unwrap();
    call(&app, "POST", &soap_url, Some(json!({ "state": "STOCKED" }))).await;
    assert_eq!(kinds(&app, "Hand Soap").await, vec!["OUT", "HAVE"]);

    // Tapped Out by mistake and straight back: no run-out on record.
    call(&app, "POST", &soap_url, Some(json!({ "state": "OUT" }))).await;
    call(&app, "POST", &soap_url, Some(json!({ "state": "STOCKED" }))).await;
    assert_eq!(kinds(&app, "Hand Soap").await, vec!["OUT", "HAVE"]);
    assert_eq!(state_of(&app, "Hand Soap").await, "STOCKED");
}

#[sqlx::test]
async fn stats_measure_frequency_and_run_outs(pool: PgPool) {
    // Eggs: bought day 0, out day 7, bought day 10, out day 18, bought day 20.
    for (kind, day) in [("BOUGHT", 0), ("OUT", 7), ("BOUGHT", 10), ("OUT", 18), ("BOUGHT", 20)] {
        sqlx::query(
            "INSERT INTO item_events (item_id, kind, source, at)
             SELECT id, $1, 'app', TIMESTAMPTZ '2026-01-01 12:00+00' + make_interval(days => $2)
             FROM items WHERE name = 'Eggs'",
        )
        .bind(kind)
        .bind(day)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = app(pool);
    let (status, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(status, StatusCode::OK);
    let rows = stats.as_array().unwrap();
    assert_eq!(rows.len(), 1); // only items with history
    let eggs = &rows[0];
    assert_eq!(eggs["name"], "Eggs");
    assert_eq!(eggs["bought"], 3);
    assert_eq!(eggs["ranOut"], 2);
    assert_eq!(eggs["daysBetweenBuys"], 10.0); // 10 and 10
    assert_eq!(eggs["daysItLasts"], 7.5); // 7 and 8
    assert_eq!(eggs["daysWithout"], 2.5); // 3 and 2
    assert_eq!(eggs["lastBought"], "2026-01-21T12:00:00Z");
    assert_eq!(eggs["due"], false); // not bought in months: no longer on a rhythm
}

#[sqlx::test]
async fn items_come_due_from_their_run_out_rhythm(pool: PgPool) {
    // Oat Milk ran out every 10 days, last time 9 days ago and was bought since.
    for (kind, days_ago) in [("OUT", 39), ("OUT", 29), ("OUT", 19), ("OUT", 9), ("BOUGHT", 8)] {
        sqlx::query(
            "INSERT INTO item_events (item_id, kind, source, at)
             SELECT id, $1, 'app', now() - make_interval(days => $2) FROM items WHERE name = 'Oat Milk'",
        )
        .bind(kind)
        .bind(days_ago)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE items SET stock_state = 'STOCKED' WHERE name = 'Oat Milk'").execute(&pool).await.unwrap();
    let app = app(pool);
    let (_, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(stats[0]["runsOutEvery"].as_f64().unwrap().round(), 10.0);
    assert_eq!(stats[0]["due"], true);
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "oat milk" }))).await;
    let (_, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(stats[0]["due"], false); // already on the list
}

async fn entry_named(app: &Router, list: &str, name: &str) -> Value {
    let id = list_id(app, list).await;
    let (_, detail) = call(app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    detail["items"].as_array().unwrap().iter().find(|i| i["name"] == name).cloned().unwrap_or(Value::Null)
}

#[sqlx::test]
async fn removing_a_fresh_mistake_leaves_no_trace(pool: PgPool) {
    let app = app(pool.clone());
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await;
    assert_eq!(added["speech"], "Okay, added paper towels to the Fred Meyer list.");
    let entry = added["item"]["id"].as_str().unwrap();
    call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert!(kinds(&app, "Paper Towels").await.is_empty());
    assert_eq!(state_of(&app, "Paper Towels").await, "UNKNOWN");

    // A removal long after the fact is not an undo: we really were out, then decided
    // we don't need it. It is not left as Out on no list.
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await;
    sqlx::query("UPDATE item_events SET at = at - interval '2 days'").execute(&pool).await.unwrap();
    let entry = added["item"]["id"].as_str().unwrap();
    call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT", "HAVE"]);
    assert_eq!(state_of(&app, "Paper Towels").await, "STOCKED");

    // Clearing something that was bought keeps the purchase.
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
    sqlx::query("UPDATE item_events SET at = at - interval '2 days'").execute(&pool).await.unwrap();
    let entry = added["item"]["id"].as_str().unwrap();
    set_checked(&app, entry, true).await;
    call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert_eq!(kinds(&app, "Eggs").await, vec!["OUT", "BOUGHT"]);
    assert_eq!(state_of(&app, "Eggs").await, "STOCKED");
}

#[sqlx::test]
async fn purchases_that_were_never_listed_are_not_run_outs(pool: PgPool) {
    let app = app(pool);
    let fred = list_id(&app, "Fred Meyer").await;

    // Typed in at the store and put straight in the cart.
    let (_, added) = call(&app, "POST", &format!("/api/v1/lists/{fred}/items"), Some(json!({ "item": "eggs" }))).await;
    let entry = added["item"]["id"].as_str().unwrap();
    set_checked(&app, entry, true).await;
    assert_eq!(kinds(&app, "Eggs").await, vec!["BOUGHT"]);
    assert_eq!(state_of(&app, "Eggs").await, "STOCKED");

    // Taken back out of the cart: we do need it. Removed as well: it never happened.
    set_checked(&app, entry, false).await;
    assert_eq!(kinds(&app, "Eggs").await, vec!["OUT"]);
    assert_eq!(state_of(&app, "Eggs").await, "OUT");
    call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert!(kinds(&app, "Eggs").await.is_empty());
    assert_eq!(state_of(&app, "Eggs").await, "UNKNOWN");

    // "Bought it" in the Pantry: a purchase with no list involved, counted once.
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let soap = stock.as_array().unwrap().iter().find(|s| s["name"] == "Hand Soap").unwrap()["id"].as_str().unwrap().to_string();
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "hand soap" }))).await;
    for _ in 0..2 {
        let (status, _) = call(&app, "POST", &format!("/api/v1/stock/{soap}"), Some(json!({ "state": "BOUGHT" }))).await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(kinds(&app, "Hand Soap").await, vec!["BOUGHT"]);
    assert_eq!(state_of(&app, "Hand Soap").await, "STOCKED");
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
}

#[sqlx::test]
async fn items_and_entries_can_be_edited(pool: PgPool) {
    let app = app(pool);
    let costco = list_id(&app, "Costco").await;
    let (_, aisles) = call(&app, "GET", "/api/v1/aisles", None).await;
    let snacks = aisles.as_array().unwrap().iter().find(|a| a["name"] == "Snacks").unwrap()["id"].clone();

    // A brand new item: fix its name, give it an aisle, keep it in the pantry, buy it at Costco.
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "siracha chips" }))).await;
    assert_eq!(added["known"], false);
    assert!(added["speech"].as_str().unwrap().contains("new one"));
    let item = added["item"]["itemId"].as_str().unwrap().to_string();
    let entry = added["item"]["id"].as_str().unwrap().to_string();
    let patch = json!({ "name": "Sriracha Chips", "aisleId": snacks, "staple": true, "usualListId": costco });
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(patch)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "name": "Eggs" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(state_of(&app, "Sriracha Chips").await, "OUT");

    // Quantity, note, and moving the line to the other list.
    let body = json!({ "quantity": 2, "note": "the big bag", "listId": costco });
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    let moved = entry_named(&app, "Costco", "Sriracha Chips").await;
    assert_eq!((moved["quantity"].as_i64(), moved["note"].as_str(), moved["aisle"].as_str()), (Some(2), Some("the big bag"), Some("Snacks")));
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "quantity": 0 }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // From now on "I'm out of sriracha chips" goes to Costco unless another list is named.
    set_checked(&app, &entry, true).await;
    let (_, again) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "sriracha chips", "list": "" }))).await;
    assert_eq!(again["list"], "Costco");
    let (_, clear) = call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListId": null, "staple": false }))).await;
    assert_eq!(clear["ok"], true);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert!(!stock.as_array().unwrap().iter().any(|s| s["name"] == "Sriracha Chips"));
}

#[sqlx::test]
async fn voice_can_stock_remove_and_read(pool: PgPool) {
    let app = app(pool);
    let say = |op: &'static str, body: Value| {
        let app = app.clone();
        async move { call(&app, "POST", &format!("/api/v1/voice/{op}"), Some(body)).await.1 }
    };
    assert_eq!(say("list", json!({})).await["speech"], "Nothing on the Fred Meyer list.");
    say("add", json!({ "item": "eggs" })).await;
    say("add", json!({ "item": "oat milk" })).await;
    assert_eq!(say("add", json!({ "item": "eggs" })).await["speech"], "You've already got eggs on the Fred Meyer list.");
    assert_eq!(say("list", json!({ "list": "" })).await["speech"], "2 things on the Fred Meyer list: eggs and oat milk.");
    assert_eq!(say("have", json!({ "item": "eggs" })).await["speech"], "Okay, we have eggs.");
    assert_eq!(state_of(&app, "Eggs").await, "STOCKED");
    assert_eq!(say("remove", json!({ "item": "oat milk" })).await["speech"], "Okay, took oat milk off the list.");
    assert_eq!(say("bought", json!({ "item": "oat milk" })).await["speech"], "Okay, logged oat milk as bought.");
    assert_eq!(kinds(&app, "Oat Milk").await, ["BOUGHT"]);
    assert_eq!(say("remove", json!({ "item": "oat milk" })).await["speech"], "I didn't find oat milk on a list.");
    assert_eq!(say("have", json!({ "item": "unobtainium" })).await["speech"], "I don't know unobtainium yet.");
    assert!(open_names(&app, "Fred Meyer").await.is_empty());

    let (status, _) = call(&app, "GET", "/api/v1/voice/sentences.yaml", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn baseline_marks_untouched_staples_as_stocked(pool: PgPool) {
    let app = app(pool);
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
    let (_, done) = call(&app, "POST", "/api/v1/stock/baseline", None).await;
    assert_eq!(done["marked"], 62);
    assert_eq!(state_of(&app, "Eggs").await, "OUT");
    assert_eq!(state_of(&app, "Hand Soap").await, "STOCKED");
    let (_, again) = call(&app, "POST", "/api/v1/stock/baseline", None).await;
    assert_eq!(again["marked"], 0);
}

#[sqlx::test]
async fn low_is_optional_and_never_a_run_out(pool: PgPool) {
    let app = app(pool);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let paper = stock.as_array().unwrap().iter().find(|s| s["name"] == "Paper Towels").unwrap()["id"].as_str().unwrap().to_string();
    let stock_url = format!("/api/v1/stock/{paper}");

    // Low: some left, so it stays off the lists.
    let (status, _) = call(&app, "POST", &stock_url, Some(json!({ "state": "LOW" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state_of(&app, "Paper Towels").await, "LOW");
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    call(&app, "POST", &stock_url, Some(json!({ "state": "LOW" }))).await; // repeat tap
    assert_eq!(kinds(&app, "Paper Towels").await, ["LOW"]);

    // Then out: on the list. Straight back to low is a correction, not a run-out.
    call(&app, "POST", &stock_url, Some(json!({ "state": "OUT" }))).await;
    assert_eq!(open_names(&app, "Fred Meyer").await, ["Paper Towels"]);
    call(&app, "POST", &stock_url, Some(json!({ "state": "LOW" }))).await;
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    assert_eq!(kinds(&app, "Paper Towels").await, ["LOW"]);

    // Picked up while at the store.
    call(&app, "POST", &stock_url, Some(json!({ "state": "BOUGHT" }))).await;
    assert_eq!(state_of(&app, "Paper Towels").await, "STOCKED");
    assert_eq!(kinds(&app, "Paper Towels").await, ["LOW", "BOUGHT"]);

    // By voice, and a low item that isn't a staple still shows up.
    let (_, said) = call(&app, "POST", "/api/v1/voice/low", Some(json!({ "item": "limes" }))).await;
    assert_eq!(said["speech"], "Okay, marked lime as running low.");
    assert_eq!(state_of(&app, "Lime").await, "LOW");
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(stock.as_array().unwrap().iter().find(|s| s["name"] == "Lime").unwrap()["staple"], false);
}

#[sqlx::test]
async fn items_come_due_from_their_buying_rhythm(pool: PgPool) {
    // Eggs bought every 7 days, last time 7 days ago.
    for days_ago in [28, 21, 14, 7] {
        sqlx::query(
            "INSERT INTO item_events (item_id, kind, source, at)
             SELECT id, 'BOUGHT', 'app', now() - make_interval(days => $1) FROM items WHERE name = 'Eggs'",
        )
        .bind(days_ago)
        .execute(&pool)
        .await
        .unwrap();
    }
    let app = app(pool);
    let (_, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(stats[0]["usualGap"].as_f64().unwrap().round(), 7.0);
    assert_eq!(stats[0]["daysSinceBought"].as_f64().unwrap().round(), 7.0);
    assert_eq!(stats[0]["due"], true);
    let (_, rhythm) = call(&app, "GET", "/api/v1/rhythm", None).await;
    assert_eq!(rhythm["trips4w"], 3); // the fourth was exactly four weeks ago
    assert!(rhythm["usualDay"].is_i64());
}

async fn stock_id(app: &Router, name: &str) -> String {
    let (_, stock) = call(app, "GET", "/api/v1/stock", None).await;
    stock.as_array().unwrap().iter().find(|s| s["name"] == name).unwrap()["id"].as_str().unwrap().to_string()
}

#[sqlx::test]
async fn ticking_shows_who_and_clears_the_other_store(pool: PgPool) {
    let app = app(pool);
    let (fred, costco) = (list_id(&app, "Fred Meyer").await, list_id(&app, "Costco").await);
    let (_, a) = call_as(&app, "Sam", "POST", &format!("/api/v1/lists/{fred}/items"), Some(json!({ "item": "eggs" }))).await;
    call_as(&app, "Sam", "POST", &format!("/api/v1/lists/{costco}/items"), Some(json!({ "item": "eggs" }))).await;
    assert_eq!(a["item"]["addedBy"], "Sam");
    assert_eq!(open_names(&app, "Costco").await, ["Eggs"]);

    // Ticked at Fred Meyer: off the Costco list, and Alex is now shopping there.
    let entry = a["item"]["id"].as_str().unwrap();
    call_as(&app, "Alex", "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": true }))).await;
    assert!(open_names(&app, "Costco").await.is_empty());
    assert_eq!(entry_named(&app, "Fred Meyer", "Eggs").await["checkedBy"], "Alex");
    let (_, now) = call(&app, "GET", "/api/v1/shopping", None).await;
    assert_eq!((now[0]["who"].as_str(), now[0]["list"].as_str()), (Some("Alex"), Some("Fred Meyer")));
    let (_, events) = call(&app, "GET", "/api/v1/events?limit=1", None).await;
    assert_eq!(events[0]["who"], "Alex");

    // Clearing the cart ends the trip.
    call_as(&app, "Alex", "DELETE", "/api/v1/shopping", None).await;
    let (_, now) = call(&app, "GET", "/api/v1/shopping", None).await;
    assert!(now.as_array().unwrap().is_empty());
}

#[sqlx::test]
async fn quantities_sets_and_new_item_aisles(pool: PgPool) {
    let app = app(pool);
    let fred = list_id(&app, "Fred Meyer").await;
    let url = format!("/api/v1/lists/{fred}/items");

    // "2 oat milk", and an item we always get two of.
    let (_, milk) = call(&app, "POST", &url, Some(json!({ "item": "oat milk", "quantity": 2 }))).await;
    assert_eq!(milk["item"]["quantity"], 2);
    let paper = stock_id(&app, "Paper Towels").await;
    call(&app, "PATCH", &format!("/api/v1/items/{paper}"), Some(json!({ "usualQuantity": 3 }))).await;
    let (_, towels) = call(&app, "POST", &url, Some(json!({ "item": "paper towels" }))).await;
    assert_eq!(towels["item"]["quantity"], 3);

    // A new item lands next to things with the same words.
    let (_, new) = call(&app, "POST", &url, Some(json!({ "item": "strawberry yogurt" }))).await;
    assert_eq!((new["known"].as_bool(), new["item"]["aisle"].as_str()), (Some(false), Some("Dairy")));

    // Sets: saved by name, unknown names skipped, replaced when saved again.
    let (status, set) = call(&app, "POST", "/api/v1/sets", Some(json!({ "name": "Taco night", "items": ["flour tortillas", "limes", "zzz"] }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(set["items"].as_array().unwrap().len(), 2);
    call(&app, "POST", "/api/v1/sets", Some(json!({ "name": "taco night", "items": ["limes"] }))).await;
    let (_, sets) = call(&app, "GET", "/api/v1/sets", None).await;
    assert_eq!(sets.as_array().unwrap().len(), 1);
    assert_eq!(sets[0]["items"], json!(["Lime"]));
    let (status, _) = call(&app, "POST", "/api/v1/sets", Some(json!({ "name": "Nothing", "items": ["zzz"] }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let id = sets[0]["id"].as_str().unwrap();
    call(&app, "DELETE", &format!("/api/v1/sets/{id}"), None).await;
    let (_, sets) = call(&app, "GET", "/api/v1/sets", None).await;
    assert!(sets.as_array().unwrap().is_empty());

    let (status, _) = call(&app, "GET", "/api/v1/export", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn pantry_changes_of_mind_and_undo(pool: PgPool) {
    let app = app(pool.clone());
    let soap = stock_id(&app, "Hand Soap").await;
    let url = format!("/api/v1/stock/{soap}");
    let tap = |state: &'static str| {
        let (app, url) = (app.clone(), url.clone());
        async move { call(&app, "POST", &url, Some(json!({ "state": state }))).await }
    };

    tap("STOCKED").await;
    sqlx::query("UPDATE item_events SET at = at - interval '1 day'").execute(&pool).await.unwrap();
    tap("LOW").await;
    tap("OUT").await; // changed our mind: it's gone, not low
    assert_eq!(kinds(&app, "Hand Soap").await, ["HAVE", "OUT"]);
    tap("UNKNOWN").await; // the undo bar: back to whatever the log says
    assert_eq!(state_of(&app, "Hand Soap").await, "STOCKED");
    assert_eq!(kinds(&app, "Hand Soap").await, ["HAVE"]);

    // "Have it" on purpose is logged even when it already was Have, once.
    tap("HAVE").await;
    tap("HAVE").await;
    assert_eq!(kinds(&app, "Hand Soap").await, ["HAVE", "HAVE"]);
}

#[sqlx::test]
async fn checking_in_resets_the_clock(pool: PgPool) {
    for days_ago in [28, 21, 14, 7] {
        sqlx::query(
            "INSERT INTO item_events (item_id, kind, source, at)
             SELECT id, 'BOUGHT', 'app', now() - make_interval(days => $1) FROM items WHERE name = 'Eggs'",
        )
        .bind(days_ago)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE items SET stock_state = 'STOCKED' WHERE name = 'Eggs'").execute(&pool).await.unwrap();
    let app = app(pool);
    let (_, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(stats[0]["due"], true);
    assert_eq!(stats[0]["recent"].as_array().unwrap().len(), 4);
    assert_eq!(stats[0]["gapSpread"].as_f64().unwrap().round(), 0.0);
    let eggs = stats[0]["id"].as_str().unwrap().to_string();
    call(&app, "POST", &format!("/api/v1/stock/{eggs}"), Some(json!({ "state": "HAVE" }))).await;
    let (_, stats) = call(&app, "GET", "/api/v1/stats", None).await;
    assert_eq!(stats[0]["due"], false);
}

#[sqlx::test]
async fn the_walk_is_learned_from_tick_order(pool: PgPool) {
    let app = app(pool.clone());
    let pos = |aisle: &'static str| {
        let app = app.clone();
        async move {
            let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": aisle_item(aisle) }))).await;
            added["item"]["aislePos"].as_i64().unwrap()
        }
    };
    fn aisle_item(aisle: &str) -> &'static str {
        match aisle {
            "Produce" => "bananas",
            "Dairy" => "eggs",
            _ => "bread",
        }
    }
    // By hand: Produce first, Dairy near the end.
    assert!(pos("Produce").await < pos("Dairy").await);

    // Four trips where Dairy was ticked first, then Bakery, then Produce.
    for day in 1..=4 {
        for (n, name) in ["Eggs", "Bread", "Banana"].iter().enumerate() {
            sqlx::query(
                "INSERT INTO item_events (item_id, kind, source, list_id, at)
                 SELECT i.id, 'BOUGHT', 'app', l.id, now() - make_interval(days => $2, mins => 30 - $3)
                 FROM items i, lists l WHERE i.name = $1 AND l.name = 'Fred Meyer'",
            )
            .bind(name)
            .bind(day * 3)
            .bind(n as i32)
            .execute(&pool)
            .await
            .unwrap();
        }
    }
    assert!(pos("Dairy").await < pos("Produce").await);
}

#[sqlx::test]
async fn things_can_be_kept_in_the_pantry_from_a_search(pool: PgPool) {
    let app = app(pool);
    // A catalog item that wasn't a staple, then one nobody has heard of.
    let (status, kept) = call(&app, "POST", "/api/v1/stock", Some(json!({"item": "limes"}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kept["name"], "Lime");
    assert_eq!(kept["staple"], true);
    let (_, again) = call(&app, "POST", "/api/v1/stock", Some(json!({"item": "Lime"}))).await;
    assert_eq!(again["id"], kept["id"], "keeping twice is the same item");
    let (_, new) = call(&app, "POST", "/api/v1/stock", Some(json!({"item": "gochujang paste"}))).await;
    assert_eq!(new["state"], "UNKNOWN");
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let names: Vec<&str> = stock.as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Lime") && names.iter().any(|n| n.eq_ignore_ascii_case("gochujang paste")));
    let (status, _) = call(&app, "POST", "/api/v1/stock", Some(json!({"item": "  "}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn new_things_land_in_aisles_people_would_guess(pool: PgPool) {
    let app = app(pool);
    let costco = list_id(&app, "Costco").await;
    let url = format!("/api/v1/lists/{costco}/items");
    for (typed, aisle) in [
        ("frozen mango chunks", "Frozen"),
        ("dish soap", "Cleaning"),
        ("cat food", "Pets"),
        ("lavender fabric softener", "Laundry"),
        ("kids toothbrush", "Personal care"),
        ("everything bagel seasoning", "Spices"),
        ("hot dog buns", "Deli"),
        ("hazelnut coffee creamer", "Dairy"),
        ("vitamin d", "Pharmacy"),
        ("quinoa salad", "Pasta, rice & beans"),
        ("birthday candles", "Other"),
    ] {
        let (_, added) = call(&app, "POST", &url, Some(json!({ "item": typed }))).await;
        assert_eq!(added["item"]["aisle"], aisle, "{typed}");
    }
    // The catalog's catch-alls are split up, and hand-picked aisles are left alone.
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let aisle_of = |n: &str| stock.as_array().unwrap().iter().find(|s| s["name"] == n).map(|s| s["aisle"].as_str().unwrap().to_string());
    assert_eq!(aisle_of("Peanut Butter").as_deref(), Some("Breakfast & spreads"));
    assert_eq!(aisle_of("Shampoo").as_deref(), Some("Personal care"));
    assert_eq!(aisle_of("Red Wine Vinegar").as_deref(), Some("Oil & vinegar"));
    assert_eq!(aisle_of("Toilet Paper").as_deref(), Some("Paper goods"));
}

#[sqlx::test]
async fn moving_an_item_teaches_the_guess(pool: PgPool) {
    let app = app(pool);
    let costco = list_id(&app, "Costco").await;
    let url = format!("/api/v1/lists/{costco}/items");
    let (_, aisles) = call(&app, "GET", "/api/v1/aisles", None).await;
    let aisle = |n: &str| aisles.as_array().unwrap().iter().find(|a| a["name"] == n).unwrap()["id"].as_str().unwrap().to_string();
    // Nobody told it about "zoodles"; it lands in Other. Moving it there teaches it.
    let (_, added) = call(&app, "POST", &url, Some(json!({ "item": "spiralized zoodles" }))).await;
    assert_eq!(added["item"]["aisle"], "Other");
    let id = added["item"]["itemId"].as_str().unwrap().to_string();
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{id}"), Some(json!({ "aisleId": aisle("Produce") }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, next) = call(&app, "POST", &url, Some(json!({ "item": "garlic zoodles" }))).await;
    assert_eq!(next["item"]["aisle"], "Produce", "last word learned");
    // A lesson beats the built-in words, and the newest lesson wins.
    let (_, soap) = call(&app, "POST", &url, Some(json!({ "item": "castile soap" }))).await;
    assert_eq!(soap["item"]["aisle"], "Personal care");
    let soap_id = soap["item"]["itemId"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/items/{soap_id}"), Some(json!({ "aisleId": aisle("Cleaning") }))).await;
    let (_, more) = call(&app, "POST", &url, Some(json!({ "item": "peppermint castile soap" }))).await;
    assert_eq!(more["item"]["aisle"], "Cleaning", "last two words learned");
}

#[sqlx::test]
async fn aisles_can_be_made_renamed_moved_and_deleted(pool: PgPool) {
    let app = app(pool);
    let names = |a: &Value| a.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (status, made) = call(&app, "POST", "/api/v1/aisles", Some(json!({ "name": "  Garage  " }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(made["name"], "Garage");
    let (_, all) = call(&app, "GET", "/api/v1/aisles", None).await;
    let order = names(&all);
    assert_eq!(&order[order.len() - 2..], ["Garage", "Other"], "new aisles go just before Other");
    let (status, _) = call(&app, "POST", "/api/v1/aisles", Some(json!({ "name": "garage" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "names are unique, any case");
    let id = made["id"].as_str().unwrap();

    // Rename, then one step earlier.
    let (_, renamed) = call(&app, "PATCH", &format!("/api/v1/aisles/{id}"), Some(json!({ "name": "Garage shelf", "shift": -1 }))).await;
    assert_eq!(renamed["name"], "Garage shelf");
    let (_, all) = call(&app, "GET", "/api/v1/aisles", None).await;
    let order = names(&all);
    let at = order.iter().position(|n| n == "Garage shelf").unwrap();
    assert_eq!(order[at + 1], "Frozen");

    // Put something in it, delete it (it goes to Other), then put it back.
    let costco = list_id(&app, "Costco").await;
    let (_, added) = call(&app, "POST", &format!("/api/v1/lists/{costco}/items"), Some(json!({ "item": "lawn seed" }))).await;
    let item = added["item"]["itemId"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "aisleId": id }))).await;
    let (status, gone) = call(&app, "DELETE", &format!("/api/v1/aisles/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(gone["moved"], json!([item]));
    let aisle_of = |list: &Value| list["items"].as_array().unwrap().iter().find(|e| e["name"] == "Lawn seed").unwrap()["aisle"].clone();
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{costco}"), None).await;
    assert_eq!(aisle_of(&detail), "Other");
    let (_, back) = call(&app, "POST", "/api/v1/aisles", Some(json!({ "name": gone["name"], "position": gone["position"], "items": gone["moved"] }))).await;
    assert_eq!(back["name"], "Garage shelf");
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{costco}"), None).await;
    assert_eq!(aisle_of(&detail), "Garage shelf");

    // Other stays.
    let (_, all) = call(&app, "GET", "/api/v1/aisles", None).await;
    let other = all.as_array().unwrap().iter().find(|a| a["name"] == "Other").unwrap()["id"].as_str().unwrap().to_string();
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/aisles/{other}"), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/aisles/{other}"), Some(json!({ "name": "Misc" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn stores_can_be_added_renamed_reordered_and_deleted(pool: PgPool) {
    let app = app(pool);
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    let names: Vec<&str> = lists.as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Fred Meyer", "Costco", "Target", "Natural Grocers"]);
    assert_eq!(lists[0]["main"], true);

    let (status, made) = call(&app, "POST", "/api/v1/lists", Some(json!({ "name": " Safeway " }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(made["name"], "Safeway");
    let (status, _) = call(&app, "POST", "/api/v1/lists", Some(json!({ "name": "target" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "names are unique ignoring case");
    let id = made["id"].as_str().unwrap().to_string();
    let (_, renamed) = call(&app, "PATCH", &format!("/api/v1/lists/{id}"), Some(json!({ "name": "Safeway Mill Plain", "shift": -1 }))).await;
    assert_eq!(renamed["name"], "Safeway Mill Plain");
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    assert_eq!(lists[3]["name"], "Safeway Mill Plain");

    // Renaming the main store keeps voice working: it goes by the flag, not the name.
    let fred = list_id(&app, "Fred Meyer").await;
    call(&app, "PATCH", &format!("/api/v1/lists/{fred}"), Some(json!({ "name": "Freddy's" }))).await;
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
    assert_eq!(added["list"], "Freddy's");
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/lists/{fred}"), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "the main store stays");

    // Deleting a store moves what's still to buy to the main store.
    let target = list_id(&app, "Target").await;
    call(&app, "POST", &format!("/api/v1/lists/{target}/items"), Some(json!({ "item": "paper towels" }))).await;
    let (status, gone) = call(&app, "DELETE", &format!("/api/v1/lists/{target}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(gone["movedTo"], "Freddy's");
    assert_eq!(gone["moved"], 1);
    assert_eq!(open_names(&app, "Freddy's").await, vec!["Eggs", "Paper Towels"]);

    // A new main store.
    let costco = list_id(&app, "Costco").await;
    let (_, now) = call(&app, "PATCH", &format!("/api/v1/lists/{costco}"), Some(json!({ "main": true }))).await;
    assert_eq!(now["main"], true);
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    assert_eq!(lists.as_array().unwrap().iter().filter(|l| l["main"] == true).count(), 1);
}

#[sqlx::test]
async fn things_have_categories_from_their_aisle_or_their_own(pool: PgPool) {
    let app = app(pool);
    let staple = |stock: &Value, name: &str| stock.as_array().unwrap().iter().find(|s| s["name"] == name).unwrap().clone();
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(staple(&stock, "Laundry Detergent")["category"], "Cleaning & laundry");
    assert_eq!(staple(&stock, "Toilet Paper")["category"], "Paper goods");

    let (_, cats) = call(&app, "GET", "/api/v1/categories", None).await;
    let cat = |n: &str| cats.as_array().unwrap().iter().find(|c| c["name"] == n).unwrap()["id"].as_str().unwrap().to_string();
    let id = stock_id(&app, "Toilet Paper").await;
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{id}"), Some(json!({ "categoryId": cat("Health & body") }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(staple(&stock, "Toilet Paper")["category"], "Health & body");
    call(&app, "PATCH", &format!("/api/v1/items/{id}"), Some(json!({ "categoryId": null }))).await;
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(staple(&stock, "Toilet Paper")["category"], "Paper goods", "null follows the aisle again");

    let (status, made) = call(&app, "POST", "/api/v1/categories", Some(json!({ "name": "Garage" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, all) = call(&app, "GET", "/api/v1/categories", None).await;
    let order: Vec<&str> = all.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(&order[order.len() - 2..], ["Garage", "Other"]);
    let garage = made["id"].as_str().unwrap();
    call(&app, "PATCH", &format!("/api/v1/categories/{garage}"), Some(json!({ "shift": -1 }))).await;

    // An aisle's category moves everything in it that didn't pick its own.
    let (_, aisles) = call(&app, "GET", "/api/v1/aisles", None).await;
    let its_aisle = staple(&stock, "Laundry Detergent")["aisle"].clone();
    let laundry = aisles.as_array().unwrap().iter().find(|a| a["name"] == its_aisle).unwrap()["id"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/aisles/{laundry}"), Some(json!({ "categoryId": garage }))).await;
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(staple(&stock, "Laundry Detergent")["category"], "Garage");

    let (_, gone) = call(&app, "DELETE", &format!("/api/v1/categories/{garage}"), None).await;
    assert!(!gone["moved"].as_array().unwrap().is_empty());
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    assert_eq!(staple(&stock, "Laundry Detergent")["category"], "Other");
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/categories/{}", cat("Other")), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn spoken_store_names_are_matched_loosely(pool: PgPool) {
    let app = app(pool);
    let to = |list: &str| json!({ "item": "paper towels", "list": list });
    for (said, store) in [
        ("the target", "Target"),
        ("Fred Meyers", "Fred Meyer"),
        ("natural grocers", "Natural Grocers"),
        ("costcos", "Costco"),
        ("shopping", "Fred Meyer"),
        ("Fred Mayer", "Fred Meyer"),
        ("natural groceries", "Natural Grocers"),
    ] {
        let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(to(said))).await;
        assert_eq!(added["list"], store, "{said}");
        call(&app, "POST", "/api/v1/voice/remove", Some(json!({ "item": "paper towels" }))).await;
    }
    let (_, read) = call(&app, "POST", "/api/v1/voice/list", Some(json!({ "list": "natural grocers" }))).await;
    assert_eq!(read["speech"], "Nothing on the Natural Grocers list.");
}

#[sqlx::test]
async fn spoken_items_that_sound_nearly_right_are_found(pool: PgPool) {
    let app = app(pool);
    let (_, first) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "dishwashing soap" }))).await;
    let (_, heard) = call(&app, "POST", "/api/v1/voice/remove", Some(json!({ "item": "dishwashing sope" }))).await;
    assert_eq!(heard["speech"], format!("Okay, took {} off the list.", first["item"]["name"].as_str().unwrap().to_lowercase()));
    // Nothing close: a new thing.
    let (_, typed) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "xylophone" }))).await;
    assert_eq!(typed["known"], false);
}

#[sqlx::test]
async fn voice_answers_stock_questions_without_changing_anything(pool: PgPool) {
    let app = app(pool);
    let (_, unknown) = call(&app, "POST", "/api/v1/voice/check", Some(json!({ "item": "kumquats" }))).await;
    assert_eq!(unknown["speech"], "I don't know kumquats yet.");

    call(&app, "POST", "/api/v1/voice/have", Some(json!({ "item": "eggs" }))).await;
    let (_, have) = call(&app, "POST", "/api/v1/voice/check", Some(json!({ "item": "eggs" }))).await;
    assert_eq!(have["speech"], "Yes, we have eggs.");

    call(&app, "POST", "/api/v1/voice/low", Some(json!({ "item": "rice" }))).await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk", "list": "costco" }))).await;
    let (_, out) = call(&app, "POST", "/api/v1/voice/check", Some(json!({ "item": "milk" }))).await;
    assert!(out["speech"].as_str().unwrap().ends_with("Already on the Costco list."), "{}", out["speech"]);

    let before = kinds(&app, "Rice").await;
    let (status, low) = call(&app, "POST", "/api/v1/voice/running-low", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(low["low"].as_array().unwrap().iter().any(|n| n == "Rice"), "{low}");
    assert!(low["speech"].as_str().unwrap().starts_with("Running low: "), "{}", low["speech"]);
    call(&app, "POST", "/api/v1/voice/check", Some(json!({ "item": "rice" }))).await;
    assert_eq!(kinds(&app, "Rice").await, before);
}

#[sqlx::test]
async fn voice_moves_removes_from_one_list_and_clears_a_list(pool: PgPool) {
    let app = app(pool);
    let (_, milk) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk", "list": "fred meyer" }))).await;
    // Only ever bought at Costco (an any-store thing would be read out on every list).
    let costco = list_id(&app, "Costco").await;
    let item = milk["item"]["itemId"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [costco] }))).await;
    let (_, moved) = call(&app, "POST", "/api/v1/voice/move", Some(json!({ "item": "milk", "list": "costco" }))).await;
    assert_eq!(moved["speech"], "Okay, moved milk from Fred Meyer to Costco.");
    let (_, again) = call(&app, "POST", "/api/v1/voice/move", Some(json!({ "item": "milk", "list": "costco" }))).await;
    assert_eq!(again["speech"], "You've already got milk on the Costco list.");
    let (_, fm) = call(&app, "POST", "/api/v1/voice/list", Some(json!({ "list": "fred meyer" }))).await;
    assert!(!fm["items"].as_array().unwrap().iter().any(|n| n == "Milk"), "{fm}");
    let (_, nowhere) = call(&app, "POST", "/api/v1/voice/move", Some(json!({ "item": "milk", "list": "narnia" }))).await;
    assert_eq!(nowhere["speech"], "I don't know a list called narnia.");

    let (_, not_there) = call(&app, "POST", "/api/v1/voice/remove", Some(json!({ "item": "milk", "list": "fred meyer" }))).await;
    assert_eq!(not_there["speech"], "I didn't find milk on the Fred Meyer list.");
    let (_, off) = call(&app, "POST", "/api/v1/voice/remove", Some(json!({ "item": "milk", "list": "costco" }))).await;
    assert_eq!(off["speech"], "Okay, took milk off the Costco list.");

    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs", "list": "costco" }))).await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "bread", "list": "costco" }))).await;
    let (_, unnamed) = call(&app, "POST", "/api/v1/voice/clear", Some(json!({}))).await;
    assert_eq!(unnamed["speech"], "Which list? Say the store, like clear the Costco list.");
    let (_, cleared) = call(&app, "POST", "/api/v1/voice/clear", Some(json!({ "list": "costco" }))).await;
    assert_eq!(cleared["speech"], "Okay, cleared 2 things off the Costco list. They're saved in the app as Cleared from Costco.");
    let (_, costco) = call(&app, "POST", "/api/v1/voice/list", Some(json!({ "list": "costco" }))).await;
    assert_eq!(costco["items"], json!([]));
    let (_, sets) = call(&app, "GET", "/api/v1/sets", None).await;
    let saved = sets.as_array().unwrap().iter().find(|s| s["name"] == "Cleared from Costco").expect("set saved");
    assert_eq!(saved["items"], json!(["Bread", "Eggs"]));
}

// ---- Changes from other programs: POST/GET /api/v1/inventory ----

const KEY: &str = "test-key-123";

fn keyed_app(pool: PgPool) -> Router {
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

/// As Kern would call it: with the API key and a name in X-Who.
async fn kern(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", "Kern").header("x-api-key", KEY);
    let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn event_count(app: &Router) -> usize {
    let (_, events) = call(app, "GET", "/api/v1/events?limit=5000", None).await;
    events.as_array().unwrap().len()
}

#[sqlx::test]
async fn inventory_needs_the_key(pool: PgPool) {
    let app = keyed_app(pool);
    let body = json!({ "requestId": "kern-0001", "action": "out", "item": "oat milk" });
    let (status, _) = call_without_key(&app, "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call_without_key(&app, "GET", "/api/v1/inventory?item=oat%20milk", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(event_count(&app).await, 0);
}

#[sqlx::test]
async fn out_once_per_request_id(pool: PgPool) {
    let app = keyed_app(pool);
    let body = json!({ "requestId": "kern-0001", "action": "out", "item": "oat milk" });
    let (status, first) = kern(&app, "POST", "/api/v1/inventory", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["outcome"], "applied");
    assert_eq!(first["replayed"], false);
    assert_eq!(first["before"], "UNKNOWN");
    assert_eq!(first["item"]["name"], "Oat Milk");
    assert_eq!(first["item"]["state"], "OUT");
    assert_eq!(first["item"]["lists"], json!(["Fred Meyer"]));
    assert_eq!(first["list"], "Fred Meyer");
    assert_eq!(first["logged"], 1);
    assert_eq!(first["changed"], true);
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Oat Milk"]);

    // A retry after a timeout: same reply, nothing new in the history.
    let (status, again) = kern(&app, "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["replayed"], true);
    assert_eq!(again["item"], first["item"]);
    assert_eq!(kinds(&app, "Oat Milk").await, vec!["OUT"]);

    // The same id for a different change is refused and changes nothing.
    let other = json!({ "requestId": "kern-0001", "action": "bought", "item": "oat milk" });
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(other)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(state_of(&app, "Oat Milk").await, "OUT");

    // Logged as the assistant, with the name it sent.
    let (_, events) = call(&app, "GET", "/api/v1/events", None).await;
    assert_eq!(events[0]["source"], "assistant");
    assert_eq!(events[0]["who"], "Kern");
}

#[sqlx::test]
async fn same_request_at_the_same_time_applies_once(pool: PgPool) {
    let app = keyed_app(pool);
    let body = json!({ "requestId": "kern-race-1", "action": "bought", "item": "peanut butter" });
    let (a, b) = tokio::join!(kern(&app, "POST", "/api/v1/inventory", Some(body.clone())), kern(&app, "POST", "/api/v1/inventory", Some(body.clone())),);
    assert_eq!(a.0, StatusCode::OK);
    assert_eq!(b.0, StatusCode::OK);
    assert_ne!(a.1["replayed"], b.1["replayed"]);
    assert_eq!(kinds(&app, "Peanut Butter").await, vec!["BOUGHT"]);
}

#[sqlx::test]
async fn a_loose_name_is_a_question_not_a_guess(pool: PgPool) {
    let app = keyed_app(pool);
    // Voice would take "dishwashr pods" as Dishwasher Pods; another program gets asked.
    let (status, reply) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0002", "action": "out", "item": "dishwashr pods" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["outcome"], "ask");
    assert_eq!(reply["candidates"][0]["name"], "Dishwasher Pods");
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "UNKNOWN");
    assert_eq!(event_count(&app).await, 0);

    // "milk" is exact; "organic milk" is not, and offers Milk.
    let (_, milk) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0003", "action": "low", "item": "organic milk" }))).await;
    assert_eq!(milk["outcome"], "ask");
    let names: Vec<&str> = milk["candidates"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Milk"), "{names:?}");

    // After asking the person, the caller sends the id it was given, with a new request id.
    let id = reply["candidates"][0]["id"].as_str().unwrap();
    let (_, done) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0004", "action": "out", "itemId": id }))).await;
    assert_eq!(done["outcome"], "applied");
    assert_eq!(state_of(&app, "Dishwasher Pods").await, "OUT");
}

#[sqlx::test]
async fn unknown_things_are_only_made_when_asked(pool: PgPool) {
    let app = keyed_app(pool);
    let (_, reply) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0005", "action": "out", "item": "Zorblax" }))).await;
    assert_eq!(reply["outcome"], "unknown");
    let (_, names) = call(&app, "GET", "/api/v1/items", None).await;
    assert!(!names.as_array().unwrap().contains(&json!("Zorblax")));

    let (_, made) =
        kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0006", "action": "out", "item": "Zorblax", "create": true, "quantity": 2 })))
            .await;
    assert_eq!(made["outcome"], "applied");
    assert_eq!(made["created"], true);
    assert_eq!(made["item"]["state"], "OUT");
    let id = list_id(&app, "Fred Meyer").await;
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    let line = detail["items"].as_array().unwrap().iter().find(|i| i["name"] == "Zorblax").unwrap().clone();
    assert_eq!(line["quantity"], 2);

    // create only goes with out.
    let (status, _) =
        kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-0007", "action": "have", "item": "Quux", "create": true }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn the_four_actions_follow_the_voice_rules(pool: PgPool) {
    let app = keyed_app(pool);
    let send = |id: &str, action: &str, extra: Value| {
        let mut body = json!({ "requestId": id, "action": action, "item": "Paper Towels" });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    // Out to a named store.
    let (_, out) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0010", "out", json!({ "list": "costco" })))).await;
    assert_eq!(out["list"], "Costco");
    assert_eq!(open_names(&app, "Costco").await, vec!["Paper Towels"]);
    // Have takes it off the list.
    let (_, have) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0011", "have", json!({})))).await;
    assert_eq!(have["before"], "OUT");
    assert_eq!(have["item"]["state"], "STOCKED");
    assert_eq!(have["item"]["lists"], json!([]));
    // Low, then low again: the second changes nothing.
    let (_, low) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0012", "low", json!({})))).await;
    assert_eq!(low["item"]["state"], "LOW");
    let (_, low2) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0013", "low", json!({})))).await;
    assert_eq!(low2["logged"], 0);
    assert_eq!(low2["changed"], false);
    // Bought.
    let (_, bought) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0014", "bought", json!({})))).await;
    assert_eq!(bought["item"]["state"], "STOCKED");
    assert_eq!(kinds(&app, "Paper Towels").await.last().unwrap(), "BOUGHT");

    // Bad requests change nothing and are not remembered.
    let before = event_count(&app).await;
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0015", "out", json!({ "list": "Narnia" })))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0016", "have", json!({ "list": "Costco" })))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(send("short", "out", json!({})))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0017", "eaten", json!({})))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(event_count(&app).await, before);
    // kern-0015 failed, so the id is still free.
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(send("kern-0015", "out", json!({})))).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn a_near_name_is_asked_about_even_with_create(pool: PgPool) {
    let app = keyed_app(pool);
    let (_, before) = call(&app, "GET", "/api/v1/items", None).await;
    let (status, reply) =
        kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-near-1", "action": "out", "item": "dishwashr pods", "create": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["outcome"], "ask");
    assert_eq!(reply["candidates"][0]["name"], "Dishwasher Pods");
    // No twin was made, nothing went on a list, nothing was logged.
    let (_, after) = call(&app, "GET", "/api/v1/items", None).await;
    assert_eq!(before, after);
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    assert_eq!(event_count(&app).await, 0);
}

#[sqlx::test]
async fn item_and_item_id_must_not_both_be_sent(pool: PgPool) {
    let app = keyed_app(pool);
    let (_, found) = kern(&app, "GET", "/api/v1/inventory?item=oat%20milk", None).await;
    let oat = found["item"]["id"].as_str().unwrap().to_string();
    let send = |body: Value| kern(&app, "POST", "/api/v1/inventory", Some(body));

    // Both: which one was meant is unknown, so neither is used.
    let (status, said) = send(json!({ "requestId": "kern-both-1", "action": "out", "item": "paper towels", "itemId": oat })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    // Neither.
    let (status, _) = send(json!({ "requestId": "kern-both-2", "action": "out" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // create makes an item from a name, so it can't go with an id.
    let (status, _) = send(json!({ "requestId": "kern-both-3", "action": "out", "itemId": oat, "create": true })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(event_count(&app).await, 0);
    assert!(open_names(&app, "Fred Meyer").await.is_empty());

    // Refused before the id was claimed: it is still free for a good request.
    let (status, ok) = send(json!({ "requestId": "kern-both-1", "action": "out", "itemId": oat })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ok["replayed"], false);
    assert_eq!(ok["item"]["name"], "Oat Milk");
}

#[sqlx::test]
async fn an_ask_is_kept_and_replayed_like_any_reply(pool: PgPool) {
    let app = keyed_app(pool);
    let body = json!({ "requestId": "kern-ask-1", "action": "low", "item": "dishwashr pods" });
    let (_, first) = kern(&app, "POST", "/api/v1/inventory", Some(body.clone())).await;
    assert_eq!(first["outcome"], "ask");
    assert_eq!(first["replayed"], false);
    // A retry of the same request gets the same question back, marked as a replay
    // (the stored reply, not a fresh look), and still changes nothing.
    let (status, again) = kern(&app, "POST", "/api/v1/inventory", Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["replayed"], true);
    assert_eq!(again["outcome"], "ask");
    assert_eq!(again["candidates"], first["candidates"]);
    // So is an unknown.
    let unknown = json!({ "requestId": "kern-ask-2", "action": "out", "item": "Zorblax" });
    let (_, u1) = kern(&app, "POST", "/api/v1/inventory", Some(unknown.clone())).await;
    let (_, u2) = kern(&app, "POST", "/api/v1/inventory", Some(unknown)).await;
    assert_eq!(u1["outcome"], "unknown");
    assert_eq!((u2["outcome"].clone(), u2["replayed"].clone()), (json!("unknown"), json!(true)));
    // Answering the question is a new request with a new id.
    let id = first["candidates"][0]["id"].as_str().unwrap();
    let (_, done) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-ask-3", "action": "low", "itemId": id }))).await;
    assert_eq!(done["outcome"], "applied");
    assert_eq!(event_count(&app).await, 1);
}

#[sqlx::test]
async fn request_ids_are_forgotten_after_thirty_days(pool: PgPool) {
    let app = keyed_app(pool.clone());
    let old = |id: &str, days: i32| {
        let pool = pool.clone();
        let id = id.to_string();
        async move {
            sqlx::query(
                "INSERT INTO applied_requests (request_id, request, reply, at)
                         VALUES ($1, '{\"requestId\":\"x\"}'::jsonb, '{}'::jsonb, now() - make_interval(days => $2))",
            )
            .bind(id)
            .bind(days)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    old("kern-old-31", 31).await;
    old("kern-old-29", 29).await;
    // Any change prunes the 31-day-old id...
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-prune-1", "action": "out", "item": "eggs" }))).await;
    assert_eq!(status, StatusCode::OK);
    let left: Vec<String> = sqlx::query_scalar("SELECT request_id FROM applied_requests ORDER BY request_id").fetch_all(&pool).await.unwrap();
    assert_eq!(left, vec!["kern-old-29", "kern-prune-1"]);
    // ...so it can be used again (a different change, applied), while the 29-day one is still held.
    let (status, reused) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-old-31", "action": "out", "item": "bananas" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reused["outcome"], "applied");
    assert_eq!(reused["replayed"], false);
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-old-29", "action": "out", "item": "bananas" }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn quantities_and_names_at_the_edges(pool: PgPool) {
    let app = keyed_app(pool);
    let send = |id: &str, extra: Value| {
        let mut body = json!({ "requestId": id, "action": "out", "item": "paper towels" });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        kern(&app, "POST", "/api/v1/inventory", Some(body))
    };
    for (n, q) in [json!(0), json!(100), json!(-1), json!(1.5), json!("2")].into_iter().enumerate() {
        let (status, _) = send(&format!("kern-q-bad-{n}"), json!({ "quantity": q })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "quantity {q}");
    }
    // A NUL or other control character in the name is refused, not a database error.
    for (n, name) in ["oat\u{0}milk", "oat\nmilk", "   "].into_iter().enumerate() {
        let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": format!("kern-name-{n}"), "action": "out", "item": name }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "item {name:?}");
    }
    let long = "x".repeat(121);
    let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-name-long", "action": "out", "item": long }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(event_count(&app).await, 0);

    // 1 and 99 are fine.
    let (status, one) = send("kern-q-1", json!({ "quantity": 1 })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["outcome"], "applied");
    let (_, most) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-q-99", "action": "out", "item": "eggs", "quantity": 99 }))).await;
    assert_eq!(most["outcome"], "applied");
    let id = list_id(&app, most["list"].as_str().unwrap()).await;
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    let eggs = detail["items"].as_array().unwrap().iter().find(|i| i["name"] == "Eggs").unwrap().clone();
    assert_eq!(eggs["quantity"], 99);
}

#[sqlx::test]
async fn looking_changes_nothing(pool: PgPool) {
    let app = keyed_app(pool);
    let (status, found) = kern(&app, "GET", "/api/v1/inventory?item=oat%20milks", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found["outcome"], "found");
    assert_eq!(found["item"]["name"], "Oat Milk");
    assert_eq!(found["item"]["state"], "UNKNOWN");
    let id = found["item"]["id"].as_str().unwrap();
    let (_, by_id) = kern(&app, "GET", &format!("/api/v1/inventory?itemId={id}"), None).await;
    assert_eq!(by_id["item"]["name"], "Oat Milk");
    let (_, near) = kern(&app, "GET", "/api/v1/inventory?item=oatmilk", None).await;
    assert_eq!(near["outcome"], "ask");
    let (_, none) = kern(&app, "GET", "/api/v1/inventory?item=zorblax", None).await;
    assert_eq!(none["outcome"], "unknown");
    assert_eq!(event_count(&app).await, 0);
}

// ---------------------------------------------------------------------------
// Phase 1 kitchen track: the API key everywhere, undo, recipes and tonight.
// ---------------------------------------------------------------------------

/// Status and headers of one request, with or without the key.
async fn raw(app: &Router, path: &str, key: Option<&str>) -> (StatusCode, axum::http::HeaderMap) {
    let mut req = Request::builder().method("GET").uri(path);
    if let Some(key) = key {
        req = req.header("x-api-key", key);
    }
    let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    (res.status(), res.headers().clone())
}

#[sqlx::test]
async fn the_whole_api_needs_the_key_when_one_is_set(pool: PgPool) {
    let app = keyed_app(pool.clone());
    for path in ["/api/v1/lists", "/api/v1/stock", "/api/v1/export", "/api/v1/recipes", "/api/v1/tonight", "/api/v1/voice/sentences.yaml", "/api/v1/kern"] {
        assert_eq!(raw(&app, path, None).await.0, StatusCode::UNAUTHORIZED, "{path} without a key");
        assert_eq!(raw(&app, path, Some("test-key-12")).await.0, StatusCode::UNAUTHORIZED, "{path} with a wrong key");
        assert_eq!(raw(&app, path, Some(KEY)).await.0, StatusCode::OK, "{path} with the key");
    }
    // Writes too, and nothing changes when refused.
    let (status, _) = call_without_key(&app, "POST", "/api/v1/stock/baseline", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(event_count(&app).await, 0);
    // Health and the app's own files stay open (the phone has to load to ask for the key).
    assert_eq!(raw(&app, "/healthz", None).await.0, StatusCode::OK);
    assert_ne!(raw(&app, "/index.html", None).await.0, StatusCode::UNAUTHORIZED);
    // With no key configured, nothing is asked for (today's LAN setup keeps working).
    let open = router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: None,
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    );
    assert_eq!(raw(&open, "/api/v1/lists", None).await.0, StatusCode::OK);
}

#[sqlx::test]
async fn every_response_carries_the_csp(pool: PgPool) {
    let cfg = Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: None,
        kern_origin: Some("https://kern.example.net/".into()),
        tz: kitchen_brain::DEFAULT_TZ.into(),
        kroger: None,
    };
    let app = router(pool.clone(), cfg);
    let (_, headers) = raw(&app, "/healthz", None).await;
    let csp = headers["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("img-src 'self';"), "{csp}");
    assert!(csp.contains("script-src 'self';"), "{csp}");
    assert!(csp.contains("connect-src 'self' https://kern.example.net;"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    let (_, kern) = call(&app, "GET", "/api/v1/kern", None).await;
    assert_eq!(kern["origin"], "https://kern.example.net");
    // Anything but a bare origin is ignored, so the CSP can't be widened by a typo.
    let cfg = Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: None,
        kern_origin: Some("https://x.net/a; img-src *".into()),
        tz: kitchen_brain::DEFAULT_TZ.into(),
        kroger: None,
    };
    let app = router(pool, cfg);
    let (_, headers) = raw(&app, "/healthz", None).await;
    assert!(headers["content-security-policy"].to_str().unwrap().contains("connect-src 'self';"));
    let (_, kern) = call(&app, "GET", "/api/v1/kern", None).await;
    assert_eq!(kern["origin"], Value::Null);
}

#[sqlx::test]
async fn undo_last_add_takes_back_the_newest_line(pool: PgPool) {
    let app = app(pool);
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await; // two separate requests, as spoken
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs", "list": "costco" }))).await;
    assert_eq!(item(&app, "Eggs").await["state"], "OUT");

    let (status, undone) = call(&app, "POST", "/api/v1/voice/undo", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(undone["undone"]["name"], "Eggs");
    assert_eq!(undone["undone"]["list"], "Costco");
    assert_eq!(undone["speech"], "Okay, took eggs back off the Costco list.");
    // An undo, not a run-out: the OUT row is gone and the state is back.
    assert!(kinds(&app, "Eggs").await.is_empty());
    assert_ne!(item(&app, "Eggs").await["state"], "OUT");
    assert!(open_names(&app, "Costco").await.is_empty());

    let (_, again) = call(&app, "POST", "/api/v1/undo-last-add", None).await;
    assert_eq!(again["undone"]["name"], "Milk");
    let (_, nothing) = call(&app, "POST", "/api/v1/voice/undo", None).await;
    assert_eq!(nothing["undone"], Value::Null);
    assert_eq!(nothing["speech"], "Nothing was added in the last ten minutes, so there's nothing to undo.");

    // A ticked line is not an add to take back.
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "bread" }))).await;
    set_checked(&app, added["item"]["id"].as_str().unwrap(), true).await;
    let (_, none) = call(&app, "POST", "/api/v1/voice/undo", None).await;
    assert_eq!(none["undone"], Value::Null);
}

async fn new_recipe(app: &Router, name: &str, lines: &[&str]) -> Value {
    let (status, r) = call(app, "POST", "/api/v1/recipes", Some(json!({ "name": name, "ingredients": lines, "steps": ["Cook it."] }))).await;
    assert_eq!(status, StatusCode::OK, "{r}");
    r
}

/// Where a catalog item stands, by exact name (pantry staple or not).
async fn item(app: &Router, name: &str) -> Value {
    let (status, found) = call(app, "GET", &format!("/api/v1/inventory?item={}", name.replace(' ', "%20")), None).await;
    assert_eq!(found["outcome"], "found", "{name}: {status} {found}");
    found["item"].clone()
}

async fn mark(app: &Router, name: &str, state: &str) {
    let id = item(app, name).await["id"].as_str().unwrap().to_string();
    let (status, _) = call(app, "POST", &format!("/api/v1/stock/{id}"), Some(json!({ "state": state }))).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test]
async fn what_can_we_make_follows_the_pantry(pool: PgPool) {
    let app = app(pool);
    let (_, empty) = call(&app, "GET", "/api/v1/tonight?day=2026-12-15", None).await;
    assert_eq!(empty["canMake"], json!([]));
    assert_eq!(empty["pick"], Value::Null);
    let (_, said) = call(&app, "POST", "/api/v1/voice/tonight", None).await;
    assert_eq!(said["speech"], "There aren't any recipes yet. Add some in the app.");

    let pancakes = new_recipe(&app, "Pancakes", &["2 cups flour", "1 cup milk", "2 eggs", "maple syrup, for serving"]).await;
    new_recipe(&app, "Garlic pasta", &["1 lb pasta", "3 cloves garlic, sliced", "2 tbsp olive oil", "water"]).await;
    let lines = pancakes["lines"].as_array().unwrap();
    assert_eq!(lines[0]["item"]["name"], "Flour");
    assert_eq!(lines[2]["item"]["name"], "Eggs");
    assert_eq!(lines[3]["need"], "untracked");

    // Nobody has marked anything: everything is "check", nothing is missing.
    let (_, t) = call(&app, "GET", "/api/v1/tonight?day=2026-12-15", None).await;
    assert_eq!(t["canMake"][0]["status"], "check");

    for name in ["Pasta", "Garlic", "Flour", "Eggs"] {
        mark(&app, name, "STOCKED").await;
    }
    mark(&app, "Olive Oil", "LOW").await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await; // out of milk
    let (_, t) = call(&app, "GET", "/api/v1/tonight?day=2026-12-15", None).await;
    let names: Vec<&str> = t["canMake"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["Garlic pasta", "Pancakes"]);
    assert_eq!(t["canMake"][0]["status"], "ready");
    assert_eq!(t["canMake"][0]["low"], 1);
    assert_eq!(t["canMake"][1]["status"], "short");
    assert_eq!(t["canMake"][1]["missing"], 1);
    let (_, said) = call(&app, "POST", "/api/v1/voice/tonight", None).await;
    assert_eq!(said["speech"], "You could make garlic pasta.");

    // Looking changes nothing.
    let before = event_count(&app).await;
    call(&app, "GET", "/api/v1/tonight", None).await;
    assert_eq!(event_count(&app).await, before);

    // Tonight's pick is per day.
    let id = pancakes["id"].as_str().unwrap();
    let (status, picked) = call(&app, "PUT", "/api/v1/tonight", Some(json!({ "day": "2026-12-15", "recipeId": id }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked["pick"]["name"], "Pancakes");
    let (_, other_day) = call(&app, "GET", "/api/v1/tonight?day=2026-12-16", None).await;
    assert_eq!(other_day["pick"], Value::Null);
    let (_, cleared) = call(&app, "DELETE", "/api/v1/tonight?day=2026-12-15", None).await;
    assert_eq!(cleared["pick"], Value::Null);
    let (status, _) = call(&app, "GET", "/api/v1/tonight?day=15-12-2026", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn recipes_can_be_added_edited_and_deleted(pool: PgPool) {
    let app = app(pool);
    let r = new_recipe(&app, "Rice bowl", &["1 cup rice"]).await;
    let id = r["id"].as_str().unwrap();
    let path = format!("/api/v1/recipes/{id}");
    let (status, _) = call(&app, "POST", "/api/v1/recipes", Some(json!({ "name": "rice  BOWL", "ingredients": [] }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(&app, "POST", "/api/v1/recipes", Some(json!({ "name": "  ", "ingredients": [] }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, edited) =
        call(&app, "PUT", &format!("/api/v1/recipes/{id}"), Some(json!({ "name": "Rice bowl", "ingredients": ["1 cup rice", "2 eggs"], "serves": "2" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(edited["lines"].as_array().unwrap().len(), 2);
    assert_eq!(edited["serves"], "2");
    assert_eq!(edited["minutes"], Value::Null, "nobody said");
    // How long it takes: kept when a phone that doesn't know about it saves, cleared by null, never nonsense.
    let put = |minutes: Option<Value>| {
        let mut body = json!({ "name": "Rice bowl", "ingredients": ["1 cup rice"] });
        if let Some(m) = minutes {
            body["minutes"] = m;
        }
        call(&app, "PUT", &path, Some(body))
    };
    assert_eq!(put(Some(json!(25))).await.1["minutes"], 25);
    assert_eq!(put(None).await.1["minutes"], 25);
    assert_eq!(put(Some(json!(0))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(put(Some(Value::Null)).await.1["minutes"], Value::Null);
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/recipes/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "GET", &format!("/api/v1/recipes/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The made-up examples arrive only when asked for, once.
    let (_, none) = call(&app, "GET", "/api/v1/recipes", None).await;
    assert_eq!(none, json!([]));
    let (_, first) = call(&app, "POST", "/api/v1/recipes/examples", None).await;
    assert_eq!(first["added"], 6);
    let (_, second) = call(&app, "POST", "/api/v1/recipes/examples", None).await;
    assert_eq!(second["added"], 0);
    let (_, all) = call(&app, "GET", "/api/v1/recipes", None).await;
    assert!(all.as_array().unwrap().iter().all(|r| r["example"] == true));
}

#[sqlx::test]
async fn recipe_links_never_reach_the_house(pool: PgPool) {
    let app = app(pool);
    for url in ["http://10.0.0.144:8600/", "http://127.0.0.1/recipe", "http://[::1]/", "http://100.100.1.1/", "file:///etc/passwd", "not a link"] {
        let (status, body) = call(&app, "POST", "/api/v1/recipes/import", Some(json!({ "url": url }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{url}: {body}");
    }
}

// ---- Kern Phase 1 tools: list get / list remove / what can we make ----

fn names_on(detail: &Value) -> Vec<String> {
    detail["items"].as_array().unwrap().iter().filter(|i| i["checked"] == false).map(|i| i["name"].as_str().unwrap().to_string()).collect()
}

#[sqlx::test]
async fn lists_can_be_read_by_store_name(pool: PgPool) {
    let app = keyed_app(pool);
    kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-get-1", "action": "out", "item": "eggs" }))).await;
    kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-get-2", "action": "out", "item": "paper towels", "list": "costco" }))).await;
    let (status, _) = call_without_key(&app, "GET", "/api/v1/lists/main", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, main) = kern(&app, "GET", "/api/v1/lists/main", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(main["name"], "Fred Meyer");
    assert_eq!(names_on(&main), vec!["Eggs"]);
    let (_, shopping) = kern(&app, "GET", "/api/v1/lists/shopping", None).await;
    assert_eq!(shopping["name"], "Fred Meyer");
    let (_, costco) = kern(&app, "GET", "/api/v1/lists/Costco", None).await;
    assert_eq!(names_on(&costco), vec!["Paper Towels"]);
    let (_, loose) = kern(&app, "GET", "/api/v1/lists/the%20fred%20meyers%20list", None).await;
    assert_eq!(loose["name"], "Fred Meyer");
    // By id, as the phones do.
    let id = costco["id"].as_str().unwrap().to_string();
    let (status, by_id) = kern(&app, "GET", &format!("/api/v1/lists/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(by_id["name"], "Costco");
    let (status, _) = kern(&app, "GET", "/api/v1/lists/narnia%20market", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn list_remove_once_per_request_id(pool: PgPool) {
    let app = keyed_app(pool);
    for (rid, item) in [("kern-rm-a", "eggs"), ("kern-rm-b", "oat milk"), ("kern-rm-c", "bread")] {
        let (status, _) = kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": rid, "action": "out", "item": item }))).await;
        assert_eq!(status, StatusCode::OK);
    }
    let body = json!({ "requestId": "kern-rm-0001", "items": ["Eggs", "oat milk", "Paper Towels", "unobtainium"] });
    let (status, _) = call_without_key(&app, "POST", "/api/v1/lists/main/remove", Some(body.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Eggs", "Oat Milk", "Bread"]);

    let (status, first) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["outcome"], "applied");
    assert_eq!(first["replayed"], false);
    assert_eq!(first["list"], "Fred Meyer");
    assert_eq!(first["removed"], json!(["Eggs", "Oat Milk"]));
    assert_eq!(first["notOnList"], json!(["Paper Towels"]));
    assert_eq!(first["unknown"], json!(["unobtainium"]));
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Bread"]);
    let events = event_count(&app).await;

    // A retry: the first reply, nothing changes.
    let (status, again) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["replayed"], true);
    assert_eq!(again["removed"], first["removed"]);
    assert_eq!(event_count(&app).await, events);

    // The same id for another list or other items is refused.
    let (status, _) = kern(
        &app,
        "POST",
        "/api/v1/lists/costco/remove",
        Some(json!({ "requestId": "kern-rm-0001", "items": ["Eggs", "oat milk", "Paper Towels", "unobtainium"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(json!({ "requestId": "kern-rm-0001", "items": ["Bread"] }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Bread"]);
}

#[sqlx::test]
async fn list_remove_asks_about_near_names_and_checks_input(pool: PgPool) {
    let app = keyed_app(pool);
    kern(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "kern-near-1", "action": "out", "item": "oat milk" }))).await;
    let (status, r) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(json!({ "requestId": "kern-near-2", "items": ["oat"] }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r["outcome"], "ask");
    assert_eq!(r["removed"], json!([]));
    assert!(r["ask"][0]["candidates"].as_array().unwrap().iter().any(|c| c["name"] == "Oat Milk"), "{r}");
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Oat Milk"]);

    for bad in [
        json!({ "requestId": "kern-bad-1", "items": [] }),
        json!({ "requestId": "x", "items": ["eggs"] }),
        json!({ "items": ["eggs"] }),
        json!({ "requestId": "kern-bad-2", "items": ["eggs"], "extra": 1 }),
        json!({ "requestId": "kern-bad-3", "items": vec!["eggs"; 21] }),
    ] {
        let (status, _) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let (status, _) = kern(&app, "POST", "/api/v1/lists/narnia%20market/remove", Some(json!({ "requestId": "kern-bad-4", "items": ["eggs"] }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A refused request is not remembered: the id can be used again.
    let (status, ok) = kern(&app, "POST", "/api/v1/lists/main/remove", Some(json!({ "requestId": "kern-bad-4", "items": ["oat milk"] }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ok["removed"], json!(["Oat Milk"]));
}

#[sqlx::test]
async fn what_can_we_make_for_kern_uses_the_tonight_ranking(pool: PgPool) {
    let app = keyed_app(pool);
    let (status, _) = call_without_key(&app, "GET", "/api/v1/recipes/makeable", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, empty) = kern(&app, "GET", "/api/v1/recipes/makeable", None).await;
    assert_eq!(empty["recipes"], json!([]));

    new_recipe(&app, "Pancakes", &["2 cups flour", "1 cup milk", "2 eggs", "maple syrup, for serving"]).await;
    new_recipe(&app, "Garlic pasta", &["1 lb pasta", "3 cloves garlic, sliced", "2 tbsp olive oil", "water"]).await;
    for name in ["Pasta", "Garlic", "Flour", "Eggs"] {
        mark(&app, name, "STOCKED").await;
    }
    mark(&app, "Olive Oil", "LOW").await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
    let before = event_count(&app).await;

    let (status, r) = kern(&app, "GET", "/api/v1/recipes/makeable", None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, tonight) = call(&app, "GET", "/api/v1/tonight?day=2026-12-15", None).await;
    let order = |v: &Value, key: &str| -> Vec<String> { v[key].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect() };
    assert_eq!(order(&r, "recipes"), order(&tonight, "canMake"));
    assert_eq!(r["recipes"][0]["name"], "Garlic pasta");
    assert_eq!(r["recipes"][0]["status"], "ready");
    assert_eq!(r["recipes"][0]["low"], json!(["Olive Oil"]));
    assert_eq!(r["recipes"][1]["missing"], json!(["Milk"]));

    let (_, hinted) = kern(&app, "GET", "/api/v1/recipes/makeable?hint=eggs", None).await;
    assert_eq!(order(&hinted, "recipes"), vec!["Pancakes"]);
    assert_eq!(hinted["hintMatched"], true);
    let (_, missed) = kern(&app, "GET", "/api/v1/recipes/makeable?hint=vegetarian&limit=1", None).await;
    assert_eq!(missed["hintMatched"], false);
    assert_eq!(order(&missed, "recipes"), vec!["Garlic pasta"]);
    assert_eq!(event_count(&app).await, before);
}

// ---- Usual stores: a set, empty = any store ----

async fn detail_of(app: &Router, list: &str) -> Value {
    let id = list_id(app, list).await;
    call(app, "GET", &format!("/api/v1/lists/{id}"), None).await.1
}

fn names_in(lines: &Value) -> Vec<String> {
    lines.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect()
}

#[sqlx::test]
async fn any_store_things_show_at_every_store(pool: PgPool) {
    let app = app(pool);
    let (fm, target, costco) = (list_id(&app, "Fred Meyer").await, list_id(&app, "Target").await, list_id(&app, "Costco").await);
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "arborio rice" }))).await;
    assert_eq!(added["list"], "Fred Meyer");
    assert_eq!(added["item"]["usualListIds"], json!([]));
    let item = added["item"]["itemId"].as_str().unwrap().to_string();
    let entry = added["item"]["id"].as_str().unwrap().to_string();

    // Any store: on Fred Meyer's list, and shown at Target and Natural Grocers too, as the same line.
    let shown = detail_of(&app, "Target").await;
    assert!(names_in(&shown["items"]).is_empty());
    assert_eq!(names_in(&shown["alsoHere"]), ["Arborio Rice"]);
    assert_eq!(shown["alsoHere"][0]["id"], entry.as_str());
    assert_eq!((shown["alsoHere"][0]["listId"].as_str(), shown["alsoHere"][0]["list"].as_str()), (Some(fm.as_str()), Some("Fred Meyer")));
    assert_eq!(names_in(&detail_of(&app, "Natural Grocers").await["alsoHere"]), ["Arborio Rice"]);
    assert!(names_in(&detail_of(&app, "Fred Meyer").await["alsoHere"]).is_empty(), "never twice on its own list");
    let (_, read) = call(&app, "POST", "/api/v1/voice/list", Some(json!({ "list": "target" }))).await;
    assert_eq!(read["speech"], "One thing on the Target list: arborio rice.");

    // Costco and Fred Meyer only: not at Target any more; Out files it at the first one.
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [costco, fm, costco] }))).await;
    assert_eq!(status, StatusCode::OK);
    let line = entry_named(&app, "Fred Meyer", "Arborio Rice").await;
    assert_eq!((line["usualListIds"].clone(), line["usualListId"].clone()), (json!([costco, fm]), json!(costco)));
    assert!(names_in(&detail_of(&app, "Target").await["alsoHere"]).is_empty());
    assert_eq!(names_in(&detail_of(&app, "Costco").await["alsoHere"]), ["Arborio Rice"]);
    let (_, read) = call(&app, "POST", "/api/v1/voice/list", Some(json!({ "list": "target" }))).await;
    assert_eq!(read["items"], json!([]));
    let (status, _) = call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [uuid_like()] }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Ticked at Target (one of its stores now): the real line on Fred Meyer's list is checked,
    // the purchase is put down to Target, and nothing is duplicated.
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [target, fm] }))).await;
    let shown = detail_of(&app, "Target").await;
    assert_eq!(shown["alsoHere"][0]["id"], entry.as_str());
    let (status, _) = call_as(&app, "Cody", "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": true, "at": target }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(entry_named(&app, "Fred Meyer", "Arborio Rice").await["checked"], true);
    assert!(names_in(&detail_of(&app, "Target").await["items"]).is_empty());
    assert!(names_in(&detail_of(&app, "Target").await["alsoHere"]).is_empty());
    assert_eq!(state_of_any(&app, "Arborio Rice").await, "STOCKED");
    let (_, events) = call(&app, "GET", "/api/v1/events", None).await;
    let bought = events.as_array().unwrap().iter().find(|e| e["name"] == "Arborio Rice" && e["kind"] == "BOUGHT").unwrap();
    assert_eq!(bought["list"], "Target");
    let (_, shopping) = call(&app, "GET", "/api/v1/shopping", None).await;
    assert_eq!(shopping[0]["list"], "Target");

    // Out again files it at the first of its stores (Target).
    let (_, again) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "arborio rice" }))).await;
    assert_eq!(again["list"], "Target");

    // Older clients send one store (exactly that one), or null (any store).
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListId": costco }))).await;
    assert_eq!(entry_named(&app, "Target", "Arborio Rice").await["usualListIds"], json!([costco]));
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListId": null }))).await;
    let line = entry_named(&app, "Target", "Arborio Rice").await;
    assert_eq!((line["usualListIds"].clone(), line["usualListId"].clone()), (json!([]), Value::Null));
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [costco] }))).await;
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": null }))).await;
    assert_eq!(entry_named(&app, "Target", "Arborio Rice").await["usualListIds"], json!([]));
}

fn uuid_like() -> String {
    "00000000-0000-4000-8000-000000000000".into()
}

async fn state_of_any(app: &Router, name: &str) -> String {
    let (_, look) = call(app, "GET", &format!("/api/v1/inventory?item={}", name.replace(' ', "%20")), None).await;
    look["item"]["state"].as_str().unwrap_or_default().to_string()
}

#[sqlx::test]
async fn taking_an_any_store_thing_off_a_store_it_shows_at(pool: PgPool) {
    let app = app(pool);
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "arborio rice" }))).await;
    let (_, off) = call(&app, "POST", "/api/v1/voice/remove", Some(json!({ "item": "arborio rice", "list": "target" }))).await;
    assert_eq!(off["removed"], true);
    assert!(open_names(&app, "Fred Meyer").await.is_empty());

    // Kern's remove reads the list the same way.
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "arborio rice" }))).await;
    let (_, gone) = call(&app, "POST", "/api/v1/lists/target/remove", Some(json!({ "requestId": "remove-rice-1", "items": ["Arborio Rice"] }))).await;
    assert_eq!(gone["removed"], json!(["Arborio Rice"]));
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
}

#[sqlx::test]
async fn low_things_and_deleted_stores_follow_the_set(pool: PgPool) {
    let app = app(pool);
    let (target, costco) = (list_id(&app, "Target").await, list_id(&app, "Costco").await);
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "arborio rice" }))).await;
    let item = added["item"]["itemId"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/items/{item}"), Some(json!({ "usualListIds": [target, costco], "staple": true }))).await;

    // A Pantry Out files it at the first of its stores.
    call(&app, "POST", &format!("/api/v1/stock/{item}"), Some(json!({ "state": "STOCKED" }))).await;
    call(&app, "POST", &format!("/api/v1/stock/{item}"), Some(json!({ "state": "OUT" }))).await;
    assert_eq!(open_names(&app, "Target").await, ["Arborio Rice"]);

    // Deleting Target drops it from the set; Costco is the usual store now.
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/lists/{target}"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let row = stock.as_array().unwrap().iter().find(|s| s["name"] == "Arborio Rice").unwrap();
    assert_eq!((row["usualListIds"].clone(), row["usualListId"].clone()), (json!([costco]), json!(costco)));
    // And deleting the last one leaves it at any store.
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/lists/{costco}"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, stock) = call(&app, "GET", "/api/v1/stock", None).await;
    let row = stock.as_array().unwrap().iter().find(|s| s["name"] == "Arborio Rice").unwrap();
    assert_eq!((row["usualListIds"].clone(), row["usualListId"].clone()), (json!([]), Value::Null));
}

#[sqlx::test(migrations = false)]
async fn the_usual_store_becomes_a_set_of_one(pool: PgPool) {
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = std::borrow::Cow::Owned(before.migrations.iter().filter(|m| m.version < 12).cloned().collect());
    before.run(&pool).await.unwrap();
    sqlx::query("UPDATE items SET usual_list_id = (SELECT id FROM lists WHERE name = 'Costco') WHERE name = 'Eggs'").execute(&pool).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let sets: Vec<(String, Vec<sqlx::types::Uuid>, Option<sqlx::types::Uuid>)> =
        sqlx::query_as("SELECT name, usual_list_ids, usual_list_id FROM items WHERE name IN ('Eggs', 'Milk') ORDER BY name").fetch_all(&pool).await.unwrap();
    let costco: sqlx::types::Uuid = sqlx::query_scalar("SELECT id FROM lists WHERE name = 'Costco'").fetch_one(&pool).await.unwrap();
    assert_eq!(sets, vec![("Eggs".into(), vec![costco], Some(costco)), ("Milk".into(), vec![], None)]);
}

/// Sprint 2 (WS5): a bare "out of X" or "we need X" carries no list word, so it can be ordinary talk
/// ("out of curiosity"). Home Assistant marks those `strict`: a known item is added as always, anything the
/// catalog doesn't know is explained and nothing is written. The explicit "add X to the list" still creates.
#[sqlx::test]
async fn strict_voice_add_never_creates_an_item(pool: PgPool) {
    let app = app(pool);
    let before = call(&app, "GET", "/api/v1/items", None).await.1.as_array().unwrap().len();

    for said in ["curiosity", "course", "time"] {
        let (status, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": said, "strict": "yes" }))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(r["result"], "unknown");
        let speech = r["speech"].as_str().unwrap();
        assert!(speech.contains(&format!("say add {said} to the list")), "{speech}");
    }
    assert_eq!(call(&app, "GET", "/api/v1/items", None).await.1.as_array().unwrap().len(), before);
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    assert!(kinds(&app, "Curiosity").await.is_empty());

    // A known item still goes on the list, strict or not (as a bool or HA's "yes").
    for strict in [json!("yes"), json!(true)] {
        let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs", "strict": strict }))).await;
        assert!(matches!(r["result"].as_str(), Some("added" | "already_on_list")), "{r}");
    }
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Eggs"]);

    // The plain form (no strict, or HA's empty string) keeps making new items, as before.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "kumquats", "strict": "" }))).await;
    assert_eq!(r["known"], false);
    assert!(open_names(&app, "Fred Meyer").await.contains(&"Kumquats".to_string()));
}

/// "Add eggs and milk to the list" is two items, not one called "Eggs And Milk". A name that is itself in
/// the catalog stays whole.
#[sqlx::test]
async fn voice_add_splits_a_spoken_list(pool: PgPool) {
    let app = app(pool);
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs and oat milk" }))).await;
    assert_eq!(r["result"], "added");
    assert_eq!(r["items"].as_array().unwrap().len(), 2);
    assert_eq!(r["speech"], "Okay, added eggs and oat milk to the Fred Meyer list.");
    let open = open_names(&app, "Fred Meyer").await;
    assert!(open.contains(&"Eggs".to_string()) && open.contains(&"Oat Milk".to_string()), "{open:?}");
    assert!(!open.iter().any(|n| n.to_lowercase().contains(" and ")));

    // Again: both already there.
    let (_, again) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs, oat milk" }))).await;
    assert_eq!(again["speech"], "You've already got eggs and oat milk on the list.");

    // One of the two is new (explicit add): it is made, and the reply says so.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs and kumquats" }))).await;
    assert!(r["speech"].as_str().unwrap().contains("new one"), "{r}");

    // A bare sentence adds nothing unless every part is known.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk and the garden", "strict": "yes" }))).await;
    assert_eq!(r["result"], "unknown");
    assert!(!open_names(&app, "Fred Meyer").await.iter().any(|n| n.to_lowercase().contains("garden")));

    // A catalog name with "and" in it is one thing (and half and half is in the catalog).
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "half and half" }))).await;
    assert_eq!(r["item"]["name"], "Half and half");
}

/// "Undo that" after "add eggs and milk" takes both back (one thing said, one undo), not just the last one.
#[sqlx::test]
async fn undo_takes_back_everything_added_in_the_same_breath(pool: PgPool) {
    let app = app(pool);
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs and oat milk" }))).await;
    let (_, undone) = call(&app, "POST", "/api/v1/voice/undo", None).await;
    assert_eq!(undone["all"].as_array().unwrap().len(), 2, "{undone}");
    assert!(undone["undone"]["name"].is_string());
    let speech = undone["speech"].as_str().unwrap();
    assert!(speech.starts_with("Okay, took ") && speech.contains("eggs") && speech.contains("oat milk") && speech.ends_with(" back."), "{speech}");
    assert!(open_names(&app, "Fred Meyer").await.is_empty());
    // And only that: an older add, over a second before, stays.
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "flour" }))).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "tortillas" }))).await;
    let (_, one) = call(&app, "POST", "/api/v1/voice/undo", None).await;
    assert_eq!(one["all"].as_array().unwrap().len(), 1);
    assert_eq!(open_names(&app, "Fred Meyer").await, vec!["Flour"]);
}

async fn items_named(pool: &PgPool, key: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM items WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

/// S2 review MED 5: "add X and Y to the list" must never make junk. A phrase that is one product stays one item even
/// the first time it is said ("half and half", "mac and cheese"); an Oxford comma is still a list; a run of items with
/// no separator ("eggs milk and bread") is not guessed at: nothing is written and the reply asks.
#[sqlx::test]
async fn voice_add_never_splits_a_product_or_makes_junk(pool: PgPool) {
    let app = app(pool.clone());
    // The first time the household says it: the catalog does not have it yet.
    sqlx::query("DELETE FROM items WHERE name_key IN ('half and half', 'mac and cheese')").execute(&pool).await.unwrap();

    // One product, said for the first time: one new item, never "Half".
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "half and half" }))).await;
    assert_eq!(r["item"]["name"], "Half and half", "{r}");
    assert_eq!(items_named(&pool, "half").await, 0, "no junk item 'Half'");
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "mac and cheese" }))).await;
    assert_eq!(r["item"]["name"], "Mac and cheese", "{r}");
    assert_eq!(items_named(&pool, "mac").await, 0, "no junk item 'Mac'");
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "salt and vinegar chips" }))).await;
    assert_eq!(r["item"]["name"], "Salt and vinegar chips", "{r}");
    assert_eq!(items_named(&pool, "vinegar chips").await, 0);

    // Two things the catalog knows ("salt and pepper") are two items, said in a list or not.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "salt and pepper" }))).await;
    assert_eq!(r["items"].as_array().map(Vec::len), Some(2), "{r}");
    assert_eq!(items_named(&pool, "salt and pepper").await, 0);
    let open = open_names(&app, "Fred Meyer").await;
    assert!(open.contains(&"Salt".to_string()) && open.contains(&"Pepper".to_string()), "{open:?}");

    // An Oxford comma is still a list.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs, and milk" }))).await;
    assert_eq!(r["items"].as_array().map(Vec::len), Some(2), "{r}");
    assert_eq!(items_named(&pool, "eggs, and milk").await, 0);
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "oat milk, eggs, and flour" }))).await;
    assert_eq!(r["items"].as_array().map(Vec::len), Some(3), "{r}");

    // A run of items with nothing between them is not guessed at: nothing is written, the reply asks.
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM items").fetch_one(&pool).await.unwrap();
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM item_events").fetch_one(&pool).await.unwrap();
    for said in ["eggs milk and bread", "eggs and and milk", "and"] {
        let (s, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": said }))).await;
        assert_eq!((s, r["result"].clone()), (StatusCode::OK, json!("unclear")), "{said}: {r}");
        assert!(r["speech"].as_str().unwrap().contains(said), "{r}");
    }
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM items").fetch_one(&pool).await.unwrap(), before, "no item was made");
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM item_events").fetch_one(&pool).await.unwrap(), events, "nothing was written");

    // A new thing next to a known one is still fine when it is a plausible item.
    let (_, r) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs and kumquats" }))).await;
    assert_eq!(r["items"].as_array().map(Vec::len), Some(2), "{r}");
}
