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
    let mut out: Vec<String> = events.as_array().unwrap().iter().filter(|e| e["name"] == name)
        .map(|e| e["kind"].as_str().unwrap().to_string()).collect();
    out.reverse(); // oldest first
    out
}

async fn set_checked(app: &Router, entry: &str, on: bool) {
    let (status, _) = call(app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": on }))).await;
    assert_eq!(status, StatusCode::OK);
}

fn app(pool: PgPool) -> Router {
    router(pool, Config { default_list: "Fred Meyer".into(), web_dir: "web/dist".into(), api_key: None })
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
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
    detail["items"].as_array().unwrap().iter().filter(|i| i["checked"] == false)
        .map(|i| i["name"].as_str().unwrap().to_string()).collect()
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
    assert_eq!(added["item"]["aisle"], "Household");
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
    let (status, _) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk", "list": "Nope" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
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
    let app = router(pool, Config { default_list: "Fred Meyer".into(), web_dir: "web/dist".into(), api_key: Some("s3cret".into()) });
    let (status, _) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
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
    assert_eq!(eggs["daysItLasts"], 7.5);      // 7 and 8
    assert_eq!(eggs["daysWithout"], 2.5);      // 3 and 2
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

    // A removal long after the fact is not an undo: we really were out.
    let (_, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "paper towels" }))).await;
    sqlx::query("UPDATE item_events SET at = at - interval '2 days'").execute(&pool).await.unwrap();
    let entry = added["item"]["id"].as_str().unwrap();
    call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert_eq!(kinds(&app, "Paper Towels").await, vec!["OUT"]);
    assert_eq!(state_of(&app, "Paper Towels").await, "OUT");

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
    let say = |op: &'static str, body: Value| { let app = app.clone(); async move { call(&app, "POST", &format!("/api/v1/voice/{op}"), Some(body)).await.1 } };
    assert_eq!(say("list", json!({})).await["speech"], "Nothing on the Fred Meyer list.");
    say("add", json!({ "item": "eggs" })).await;
    say("add", json!({ "item": "oat milk" })).await;
    assert_eq!(say("add", json!({ "item": "eggs" })).await["speech"], "You've already got eggs on the Fred Meyer list.");
    assert_eq!(say("list", json!({ "list": "" })).await["speech"], "2 things on the Fred Meyer list: eggs and oat milk.");
    assert_eq!(say("have", json!({ "item": "eggs" })).await["speech"], "Okay, we have eggs.");
    assert_eq!(state_of(&app, "Eggs").await, "STOCKED");
    assert_eq!(say("remove", json!({ "item": "oat milk" })).await["speech"], "Okay, took oat milk off the list.");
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
