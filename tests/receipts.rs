//! Receipts: ingestion (text and Kroger purchase-history JSON), duplicate protection, the
//! tick-off window, the review queue, "uncertain changes nothing", the buying-rhythm numbers and
//! Tonight's tie-breaker. Synthetic receipts only (tests/fixtures/receipts). Each test gets its
//! own database.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use chrono::{DateTime, Duration, Utc};
use http_body_util::BodyExt;
use kitchen_brain::{recipes, router, store, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const FRED: &str = include_str!("fixtures/receipts/fred_meyer.txt");
const COSTCO: &str = include_str!("fixtures/receipts/costco.txt");
const KROGER: &str = include_str!("fixtures/receipts/kroger_purchase_history.json");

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
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", "Sam");
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// POST a receipt and expect it to be accepted.
async fn post(app: &Router, body: Value) -> Value {
    let (status, r) = call(app, "POST", "/api/v1/receipts", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{r}");
    r
}

/// The fixture's date moved to `days_ago` days back (so it is never in the future).
/// The receipt is rung up at 5:42 PM Pacific, so its date is the household's day (8 h behind UTC), not the UTC one:
/// with a UTC date it lands a day later every evening after 4 PM Pacific.
fn fred(days_ago: i64) -> String {
    FRED.replace("12/14/2026", &(Utc::now() - Duration::hours(8) - Duration::days(days_ago)).format("%m/%d/%Y").to_string())
}

async fn item(pool: &PgPool, key: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM items WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

async fn state(pool: &PgPool, key: &str) -> String {
    sqlx::query_scalar("SELECT stock_state FROM items WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

/// BOUGHT events of an item, oldest first: (source, at).
async fn bought(pool: &PgPool, key: &str) -> Vec<(String, DateTime<Utc>)> {
    sqlx::query_as("SELECT e.source, e.at FROM item_events e JOIN items i ON i.id = e.item_id WHERE i.name_key = $1 AND e.kind = 'BOUGHT' ORDER BY e.at, e.id")
        .bind(key)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}")).fetch_one(pool).await.unwrap()
}

/// Every row of the tables the inventory rules touch, to compare before and after.
async fn snapshot(pool: &PgPool) -> String {
    let mut out = String::new();
    for table in ["items", "item_events", "list_entries"] {
        let rows: String =
            sqlx::query_scalar(&format!("SELECT coalesce(json_agg(t ORDER BY t::text), '[]')::text FROM {table} t")).fetch_one(pool).await.unwrap();
        out.push_str(&rows);
    }
    out
}

fn line<'a>(r: &'a Value, name: &str) -> &'a Value {
    r["receipts"][0]["lines"].as_array().unwrap().iter().find(|l| l["name"] == name).unwrap_or_else(|| panic!("no line {name}: {r}"))
}

async fn list_id(app: &Router, name: &str) -> String {
    let (_, lists) = call(app, "GET", "/api/v1/lists", None).await;
    lists.as_array().unwrap().iter().find(|l| l["name"] == name).unwrap()["id"].as_str().unwrap().to_string()
}

/// Links an item to a GTIN the way a Kroger pick does.
async fn link(pool: &PgPool, key: &str, gtin: &str) {
    sqlx::query("INSERT INTO products (gtin14, provenance) VALUES ($1, 'kroger') ON CONFLICT DO NOTHING").bind(gtin).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO item_products (item_id, gtin14, how) VALUES ($1, $2, 'kroger_pick')")
        .bind(item(pool, key).await)
        .bind(gtin)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test]
async fn the_migrations_make_the_tables_and_a_receipt_event_source(pool: PgPool) {
    for v in [20, 21] {
        let ok: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM _sqlx_migrations WHERE version = $1 AND success)").bind(v).fetch_one(&pool).await.unwrap();
        assert!(ok, "migration {v}");
    }
    let r = sqlx::query("INSERT INTO item_events (item_id, kind, source) SELECT id, 'BOUGHT', 'receipt' FROM items LIMIT 1").execute(&pool).await;
    assert!(r.is_ok(), "receipt is an event source");
    let r = sqlx::query("INSERT INTO item_events (item_id, kind, source) SELECT id, 'BOUGHT', 'email' FROM items LIMIT 1").execute(&pool).await;
    assert!(r.is_err(), "other sources are still refused");
}

#[sqlx::test]
async fn a_text_receipt_logs_what_is_certain_and_queues_the_rest(pool: PgPool) {
    let app = app(pool.clone());
    let milk_before = snapshot_of(&pool, "milk").await;
    let r = post(&app, json!({ "text": fred(3) })).await;
    assert_eq!(r["duplicate"], false);
    assert_eq!(r["counts"], json!({ "lines": 7, "bought": 4, "covered": 0, "pending": 3, "ignored": 0 }), "{r}");
    let rec = &r["receipts"][0];
    assert_eq!(rec["retailer"], "fred_meyer");
    assert_eq!(rec["totalCents"], 3410);

    // Certain: an exact name, a plural ("BANANAS" is Banana), with the size taken out ("EGGS 12 CT").
    for (name, key, how) in
        [("BANANAS", "banana", "name"), ("EGGS", "eggs", "name"), ("CHEDDAR CHEESE", "cheddar cheese", "name"), ("BUTTER", "butter", "name")]
    {
        let l = line(&r, name);
        assert_eq!((l["status"].as_str(), l["how"].as_str()), (Some("bought"), Some(how)), "{name}");
        assert_eq!(state(&pool, key).await, "STOCKED", "{name}");
        let events = bought(&pool, key).await;
        assert_eq!(events.len(), 1, "{name}");
        assert_eq!(events[0].0, "receipt");
    }
    // At the receipt's own time (5:42 pm Pacific), not at ingestion.
    let at = bought(&pool, "eggs").await[0].1;
    assert!(at < Utc::now() - Duration::days(2), "{at}");
    let local: String = sqlx::query_scalar("SELECT to_char($1 AT TIME ZONE 'America/Los_Angeles', 'HH24:MI')").bind(at).fetch_one(&pool).await.unwrap();
    assert_eq!(local, "17:42");
    // Quantity and price are kept as the record, never as stock.
    assert_eq!((line(&r, "BUTTER")["quantity"].as_i64(), line(&r, "BUTTER")["priceCents"].as_i64()), (Some(2), Some(858)));
    assert_eq!(bought(&pool, "butter").await.len(), 1, "two butters, one purchase");

    // Not certain: nothing logged for them, and their stock is exactly as it was.
    for name in ["OATLY OAT MILK", "FM 2% MILK GAL", "KRO PAPER TWL"] {
        assert_eq!(line(&r, name)["status"], "pending", "{name}");
    }
    assert!(bought(&pool, "oat milk").await.is_empty());
    assert!(bought(&pool, "milk").await.is_empty());
    assert!(bought(&pool, "paper towels").await.is_empty());
    assert_eq!(snapshot_of(&pool, "milk").await, milk_before);
    assert_eq!(count(&pool, "item_events WHERE source = 'receipt'").await, 4);
}

async fn snapshot_of(pool: &PgPool, key: &str) -> String {
    sqlx::query_scalar("SELECT row_to_json(i)::text FROM items i WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

#[sqlx::test]
async fn uncertain_lines_change_nothing_at_all(pool: PgPool) {
    let app = app(pool.clone());
    let before = snapshot(&pool).await;
    let day = (Utc::now() - Duration::days(1)).format("%m/%d/%Y");
    let r = post(&app, json!({ "text": format!("FRED MEYER\n{day}\nTC# 9\nSIMPLE TRUTH GRANOLA 12OZ  5.99 F\nKRO PAPER TWL  8.99 T\nOATLY OAT MILK 0019064664101  4.99 F\n") })).await;
    assert_eq!(r["counts"]["pending"], 3, "{r}");
    assert_eq!(r["counts"]["bought"], 0);
    assert_eq!(snapshot(&pool).await, before, "no item, event or list line moved");
    assert_eq!(count(&pool, "receipt_lines WHERE status = 'pending'").await, 3);
}

#[sqlx::test]
async fn the_same_receipt_twice_changes_nothing(pool: PgPool) {
    let app = app(pool.clone());
    let text = fred(2);
    post(&app, json!({ "text": text })).await;
    let after_first = snapshot(&pool).await;
    let lines = count(&pool, "receipt_lines").await;

    let again = post(&app, json!({ "text": text })).await;
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["receipts"][0]["duplicate"], true);
    assert_eq!(snapshot(&pool).await, after_first);
    assert_eq!((count(&pool, "receipts").await, count(&pool, "receipt_lines").await), (1, lines));

    // The same receipt without its id (a photo of it, retyped) is the same content.
    let no_id: String = text.lines().filter(|l| !l.starts_with("TC#")).collect::<Vec<_>>().join("\n");
    let no_id = post(&app, json!({ "text": no_id })).await;
    assert_eq!(no_id["duplicate"], true, "{no_id}");
    assert_eq!(snapshot(&pool).await, after_first);

    // Another day's receipt with the same items is another receipt.
    let other = post(&app, json!({ "text": fred(5).replace("TC# 4821 0093 1177 2650", "TC# 1111 2222 3333 4444") })).await;
    assert_eq!(other["duplicate"], false);
    assert_eq!(count(&pool, "receipts").await, 2);

    // And the same id from another store is another receipt.
    let costco = post(&app, json!({ "retailer": "costco", "text": text })).await;
    assert_eq!(costco["duplicate"], false);
}

#[sqlx::test]
async fn two_posts_at_once_still_make_one_receipt(pool: PgPool) {
    let app = app(pool.clone());
    let text = fred(2);
    let (a, b) = tokio::join!(
        call(&app, "POST", "/api/v1/receipts", Some(json!({ "text": text }))),
        call(&app, "POST", "/api/v1/receipts", Some(json!({ "text": text })))
    );
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!([&a.1, &b.1].iter().filter(|r| r["duplicate"] == true).count(), 1);
    assert_eq!(count(&pool, "receipts").await, 1);
    assert_eq!(bought(&pool, "eggs").await.len(), 1);
}

/// Eggs listed and ticked off at the store: one BOUGHT, logged by a person.
async fn ticked_off(app: &Router, pool: &PgPool, item_name: &str, hours_ago: i64) {
    let fred = list_id(app, "Fred Meyer").await;
    let (_, added) = call(app, "POST", &format!("/api/v1/lists/{fred}/items"), Some(json!({ "item": item_name }))).await;
    let entry = added["item"]["id"].as_str().unwrap();
    let (status, _) = call(app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "checked": true }))).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE item_events SET at = at - make_interval(hours => $1::int) WHERE kind IN ('BOUGHT', 'OUT')")
        .bind(hours_ago as i32)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test]
async fn a_tick_off_within_the_window_is_the_same_purchase(pool: PgPool) {
    let app = app(pool.clone());
    // Ticked off 20 hours ago; the receipt is stamped 1 hour ago (still the same trip: 19 h apart).
    ticked_off(&app, &pool, "eggs", 20).await;
    let stamp = (Utc::now() - Duration::hours(1)).to_rfc3339();
    let r = post(&app, json!({ "retailer": "fred meyer", "purchasedAt": stamp, "text": "EGGS 12 CT  3.29 F\nMILK  3.49 F\nTC# 77" })).await;
    assert_eq!(line(&r, "EGGS")["status"], "covered", "{r}");
    assert_eq!(line(&r, "MILK")["status"], "bought");
    let eggs = bought(&pool, "eggs").await;
    assert_eq!(eggs.len(), 1, "no double count");
    assert_eq!(eggs[0].0, "app", "the person's purchase stands");
    assert_eq!(state(&pool, "eggs").await, "STOCKED");
    // The line points at the purchase it was matched to.
    let ev: Option<i64> = sqlx::query_scalar("SELECT event_id FROM receipt_lines WHERE name = 'EGGS'").fetch_one(&pool).await.unwrap();
    let real: i64 = sqlx::query_scalar("SELECT id FROM item_events WHERE kind = 'BOUGHT' AND source = 'app'").fetch_one(&pool).await.unwrap();
    assert_eq!(ev, Some(real));
    // Milk had no tick-off: that one is new.
    assert_eq!(bought(&pool, "milk").await.len(), 1);
}

#[sqlx::test]
async fn a_tick_off_outside_the_window_is_another_purchase(pool: PgPool) {
    let app = app(pool.clone());
    // Ticked off 30 hours before the receipt's time: a different trip, so both count.
    ticked_off(&app, &pool, "eggs", 31).await;
    let stamp = (Utc::now() - Duration::hours(1)).to_rfc3339();
    let r = post(&app, json!({ "retailer": "fred meyer", "purchasedAt": stamp, "text": "EGGS 12 CT  3.29 F\nTC# 78" })).await;
    assert_eq!(line(&r, "EGGS")["status"], "bought", "{r}");
    let eggs = bought(&pool, "eggs").await;
    assert_eq!(eggs.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["app", "receipt"]);
}

#[sqlx::test]
async fn the_window_is_exactly_a_day_either_side(pool: PgPool) {
    let app = app(pool.clone());
    let eggs = item(&pool, "eggs").await;
    let at = Utc::now() - Duration::days(3);
    // A person's purchase 23h50m after the receipt's time: inside. 24h10m before another: outside.
    sqlx::query("INSERT INTO item_events (item_id, kind, source, at) VALUES ($1, 'BOUGHT', 'voice', $2)")
        .bind(eggs)
        .bind(at + Duration::minutes(23 * 60 + 50))
        .execute(&pool)
        .await
        .unwrap();
    let r = post(&app, json!({ "retailer": "costco", "purchasedAt": at.to_rfc3339(), "text": "EGGS 7.49 A\nTC# 1" })).await;
    assert_eq!(line(&r, "EGGS")["status"], "covered");
    let r = post(&app, json!({ "retailer": "costco", "purchasedAt": (at - Duration::minutes(5)).to_rfc3339(), "text": "EGGS 7.49 A\nTC# 2" })).await;
    assert_eq!(line(&r, "EGGS")["status"], "covered", "23h55m apart");
    let r = post(&app, json!({ "retailer": "costco", "purchasedAt": (at - Duration::minutes(11)).to_rfc3339(), "text": "EGGS 7.49 A\nTC# 3" })).await;
    assert_eq!(line(&r, "EGGS")["status"], "bought", "24h01m apart");
}

#[sqlx::test]
async fn two_receipts_for_the_same_item_are_two_purchases_and_one_receipt_is_one(pool: PgPool) {
    let app = app(pool.clone());
    let a = (Utc::now() - Duration::days(9)).to_rfc3339();
    let b = (Utc::now() - Duration::days(2)).to_rfc3339();
    let r = post(&app, json!({ "retailer": "target", "purchasedAt": a, "text": "EGGS 3.29 T\nEGGS 3.29 T\nTC# 5" })).await;
    assert_eq!(r["counts"], json!({ "lines": 2, "bought": 1, "covered": 1, "pending": 0, "ignored": 0 }), "same item twice on a receipt is one purchase");
    post(&app, json!({ "retailer": "target", "purchasedAt": b, "text": "EGGS 3.29 T\nTC# 6" })).await;
    assert_eq!(bought(&pool, "eggs").await.len(), 2);
}

#[sqlx::test]
async fn a_receipt_older_than_a_run_out_is_history_only(pool: PgPool) {
    let app = app(pool.clone());
    // Milk ran out yesterday (it is on the list); a receipt from last week must not undo that.
    let (_, _) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
    sqlx::query("UPDATE item_events SET at = now() - interval '1 day'").execute(&pool).await.unwrap();
    let week = (Utc::now() - Duration::days(7)).to_rfc3339();
    let r = post(&app, json!({ "retailer": "fred meyer", "purchasedAt": week, "text": "MILK 3.49 F\nTC# 9" })).await;
    assert_eq!(line(&r, "MILK")["status"], "bought");
    assert_eq!(state(&pool, "milk").await, "OUT", "the run-out is newer");
    assert_eq!(count(&pool, "list_entries").await, 1, "still on the list");
    assert_eq!(bought(&pool, "milk").await.len(), 1, "but the purchase is in the history");
    let last: Option<DateTime<Utc>> = sqlx::query_scalar("SELECT last_bought_at FROM items WHERE name_key = 'milk'").fetch_one(&pool).await.unwrap();
    assert!(last.is_some());

    // A receipt newer than the run-out is a purchase: stocked, off the list.
    let after = (Utc::now() - Duration::hours(2)).to_rfc3339();
    post(&app, json!({ "retailer": "fred meyer", "purchasedAt": after, "text": "MILK 3.49 F\nTC# 10" })).await;
    assert_eq!(state(&pool, "milk").await, "STOCKED");
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM list_entries WHERE NOT checked").fetch_one(&pool).await.unwrap();
    assert_eq!(open, 0, "ticked off the list by the receipt");
}

#[sqlx::test]
async fn a_receipt_must_say_when_and_never_in_the_future(pool: PgPool) {
    let app = app(pool.clone());
    let (status, r) = call(&app, "POST", "/api/v1/receipts", Some(json!({ "text": "FRED MEYER\nMILK 3.49 F" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    let (status, _) = call(&app, "POST", "/api/v1/receipts", Some(json!({ "retailer": "costco", "purchasedAt": "2999-01-01", "text": "MILK 3.49 F" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(&app, "POST", "/api/v1/receipts", Some(json!({ "purchasedAt": "2026-12-01", "text": "MILK 3.49 F" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no store named or found");
    let (status, _) = call(&app, "POST", "/api/v1/receipts", Some(json!({ "retailer": "costco", "purchasedAt": "2026-12-01" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) =
        call(&app, "POST", "/api/v1/receipts", Some(json!({ "retailer": "costco", "purchasedAt": "2026-12-01", "text": "no prices here" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(count(&pool, "receipts").await, 0);
}

#[sqlx::test]
async fn the_review_queue_lists_what_waits_and_suggests_never_decides(pool: PgPool) {
    let app = app(pool.clone());
    post(&app, json!({ "text": fred(3) })).await;
    let (status, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(q["total"], 3);
    let oat = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "OATLY OAT MILK").unwrap();
    let names: Vec<&str> = oat["candidates"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Oat Milk", "Milk"], "every word of the item is in the line, most words first");
    assert_eq!((oat["size"].as_str(), oat["priceCents"].as_i64(), oat["retailer"].as_str()), (Some("64OZ"), Some(499), Some("fred_meyer")));
    let towel = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "KRO PAPER TWL").unwrap();
    assert!(towel["candidates"].as_array().unwrap().is_empty(), "no look-alike is offered");
}

#[sqlx::test]
async fn confirming_logs_the_purchase_once_and_remembers_the_answer(pool: PgPool) {
    let app = app(pool.clone());
    // Two receipts both carry the Oatly line; the second has another id and day.
    post(&app, json!({ "text": fred(6) })).await;
    post(&app, json!({ "text": fred(3).replace("TC# 4821 0093 1177 2650", "TC# 5555 6666") })).await;
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    assert_eq!(q["total"], 6);
    let oat_lines: Vec<&Value> = q["lines"].as_array().unwrap().iter().filter(|l| l["name"] == "OATLY OAT MILK").collect();
    assert_eq!(oat_lines.len(), 2);
    let newest = oat_lines[0]["id"].as_str().unwrap().to_string(); // newest receipt first
    let oat = item(&pool, "oat milk").await;

    let (status, done) = call(&app, "POST", &format!("/api/v1/receipts/lines/{newest}/confirm"), Some(json!({ "itemId": oat, "remember": true }))).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!((done["changed"].as_bool(), done["status"].as_str(), done["alsoSettled"].as_i64()), (Some(true), Some("bought"), Some(1)));
    // Both receipts' lines became purchases at their own days; stock is STOCKED.
    let events = bought(&pool, "oat milk").await;
    assert_eq!(events.len(), 2);
    assert!(events[0].1 < events[1].1);
    assert_eq!(state(&pool, "oat milk").await, "STOCKED");

    // Confirming again, or the other line, is a no-op.
    let before = snapshot(&pool).await;
    let (_, again) = call(&app, "POST", &format!("/api/v1/receipts/lines/{newest}/confirm"), Some(json!({ "itemId": oat }))).await;
    assert_eq!((again["changed"].as_bool(), again["status"].as_str()), (Some(false), Some("bought")));
    assert_eq!(snapshot(&pool).await, before);

    // Next time the same printed line is certain: it was a person's answer, remembered.
    let third = post(&app, json!({ "text": fred(1).replace("TC# 4821 0093 1177 2650", "TC# 7777 8888") })).await;
    let l = line(&third, "OATLY OAT MILK");
    assert_eq!((l["status"].as_str(), l["how"].as_str()), (Some("bought"), Some("alias")), "{third}");
    assert_eq!(bought(&pool, "oat milk").await.len(), 3);

    // An item that is not in the catalog is a 404 and changes nothing.
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let some = q["lines"][0]["id"].as_str().unwrap().to_string();
    let (status, _) = call(&app, "POST", &format!("/api/v1/receipts/lines/{some}/confirm"), Some(json!({ "itemId": Uuid::new_v4() }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "POST", &format!("/api/v1/receipts/lines/{}/confirm", Uuid::new_v4()), Some(json!({ "itemId": oat }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn confirming_without_remembering_settles_only_that_line(pool: PgPool) {
    let app = app(pool.clone());
    post(&app, json!({ "text": fred(6) })).await;
    post(&app, json!({ "text": fred(3).replace("TC# 4821 0093 1177 2650", "TC# 5555 6666") })).await;
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let id = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "FM 2% MILK GAL").unwrap()["id"].as_str().unwrap().to_string();
    let milk = item(&pool, "milk").await;
    let (_, done) = call(&app, "POST", &format!("/api/v1/receipts/lines/{id}/confirm"), Some(json!({ "itemId": milk, "remember": false }))).await;
    assert_eq!(done["alsoSettled"], 0);
    assert_eq!(count(&pool, "receipt_lines WHERE status = 'pending'").await, 5);
    assert_eq!(count(&pool, "receipt_aliases").await, 0);
}

#[sqlx::test]
async fn ignoring_changes_no_stock_and_can_be_remembered(pool: PgPool) {
    let app = app(pool.clone());
    post(&app, json!({ "text": fred(3) })).await;
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let id = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "KRO PAPER TWL").unwrap()["id"].as_str().unwrap().to_string();
    let before = snapshot(&pool).await;
    let (status, done) = call(&app, "POST", &format!("/api/v1/receipts/lines/{id}/ignore"), Some(json!({ "remember": true }))).await;
    assert_eq!((status, done["status"].as_str()), (StatusCode::OK, Some("ignored")));
    assert_eq!(snapshot(&pool).await, before, "ignoring logs nothing");
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    assert_eq!(q["total"], 2);
    // Remembered: it is ignored on arrival next time.
    let again = post(&app, json!({ "text": fred(1).replace("TC# 4821 0093 1177 2650", "TC# 9") })).await;
    assert_eq!(line(&again, "KRO PAPER TWL")["status"], "ignored");
}

#[sqlx::test]
async fn a_kroger_export_matches_by_gtin_when_an_item_is_linked_to_it(pool: PgPool) {
    let app = app(pool.clone());
    link(&pool, "milk", "00011110415509").await; // a Kroger pick of Fred Meyer's milk
    let when = (Utc::now() - Duration::days(2)).to_rfc3339();
    let body: Value = serde_json::from_str(&KROGER.replace("2026-12-15T18:12:00-08:00", &when)).unwrap();
    let r = post(&app, json!({ "json": body.clone() })).await;
    let rec = &r["receipts"][0];
    assert_eq!((rec["retailer"].as_str(), rec["format"].as_str(), rec["skipped"].as_i64()), (Some("fred_meyer"), Some("kroger_json"), Some(2)));
    let milk = line(&r, "Fred Meyer 2% Reduced Fat Milk Gallon");
    assert_eq!((milk["status"].as_str(), milk["how"].as_str()), (Some("bought"), Some("gtin")), "{r}");
    assert_eq!(milk["item"]["name"], "Milk");
    assert_eq!(line(&r, "Banana")["how"], "name");
    assert_eq!(line(&r, "Oatly Dairy Free Original Oatmilk")["status"], "pending", "an unlinked product is a question");
    assert_eq!(line(&r, "Swanson Chicken Broth 32 oz")["status"], "pending", "'chicken broth' is inside the line, not the line");
    assert_eq!(r["counts"], json!({ "lines": 4, "bought": 2, "covered": 0, "pending": 2, "ignored": 0 }));

    // The product ids were registered with their GTINs (Kroger's check-dropped upc, done right).
    let gtin: Option<String> =
        sqlx::query_scalar("SELECT gtin14 FROM product_ids WHERE source = 'kroger_upc13' AND raw_id = '0019064664101'").fetch_one(&pool).await.unwrap();
    assert_eq!(gtin.as_deref(), Some("00190646641016"));
    // Pasting the export again changes nothing.
    let before = snapshot(&pool).await;
    let again = post(&app, json!({ "json": body })).await;
    assert_eq!(again["duplicate"], true);
    assert_eq!(snapshot(&pool).await, before);
}

#[sqlx::test]
async fn disagreeing_or_shared_evidence_is_a_question_not_a_guess(pool: PgPool) {
    let app = app(pool.clone());
    // The GTIN is linked to Oat Milk, but the line's name is exactly Milk: two answers.
    link(&pool, "oat milk", "00190646641016").await;
    // And one GTIN shared by two items.
    link(&pool, "butter", "00011110415509").await;
    link(&pool, "eggs", "00011110415509").await;
    let before = snapshot(&pool).await;
    let when = (Utc::now() - Duration::days(1)).to_rfc3339();
    let body = json!({ "data": { "receiptId": "X1", "purchaseDate": when, "items": [
        { "upc": "0019064664101", "description": "Milk", "price": 4.99 },
        { "upc": "0001111041550", "description": "Fred Meyer 2% Reduced Fat Milk Gallon", "price": 3.49 }
    ] } });
    let r = post(&app, json!({ "json": body })).await;
    assert_eq!(r["counts"]["pending"], 2, "{r}");
    assert_eq!(snapshot(&pool).await, before);
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let ids = |name: &str| -> Vec<String> {
        let l = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == name).unwrap();
        let mut v: Vec<String> = l["candidates"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect();
        v.sort();
        v
    };
    assert_eq!(ids("Milk"), ["Milk", "Oat Milk"]);
    assert_eq!(ids("Fred Meyer 2% Reduced Fat Milk Gallon"), ["Butter", "Eggs"]);
}

#[sqlx::test]
async fn costco_item_numbers_wait_for_a_person_and_are_remembered(pool: PgPool) {
    let app = app(pool.clone());
    let day = (Utc::now() - Duration::days(5)).format("%m/%d/%Y").to_string();
    let text = COSTCO.replace("12/10/2026", &day);
    let r = post(&app, json!({ "text": text })).await;
    assert_eq!(line(&r, "EGGS")["status"], "bought");
    assert_eq!(line(&r, "OLIVE OIL")["status"], "bought");
    let tissue = line(&r, "KS BATH TISSUE");
    assert_eq!(tissue["status"], "pending");
    // The item number is on record as unconfirmed, never a GTIN.
    let (gtin, why): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT gtin14, no_gtin FROM product_ids WHERE source = 'costco_item' AND raw_id = '1850733'").fetch_one(&pool).await.unwrap();
    assert_eq!((gtin, why.as_deref()), (None, Some("unconfirmed")));
    // A person says it is toilet paper, once; next month's receipt knows by the item number alone.
    let tp = item(&pool, "toilet paper").await;
    let (_, done) =
        call(&app, "POST", &format!("/api/v1/receipts/lines/{}/confirm", tissue["id"].as_str().unwrap()), Some(json!({ "itemId": tp, "remember": true })))
            .await;
    assert_eq!(done["status"], "bought");
    let next = post(&app, json!({ "retailer": "costco", "purchasedAt": (Utc::now() - Duration::days(1)).to_rfc3339(), "text": "E 1850733 KIRKLAND BATH TISSUE 30 ROLL 21.99 A\nTC# 4" })).await;
    let l = line(&next, "KIRKLAND BATH TISSUE");
    assert_eq!((l["status"].as_str(), l["how"].as_str()), (Some("bought"), Some("alias")), "{next}");
}

#[sqlx::test]
async fn the_receipt_routes_need_the_household_key(pool: PgPool) {
    let app = router(
        pool,
        Config {
            default_list: "Fred Meyer".into(),
            web_dir: "web/dist".into(),
            api_key: Some("k".into()),
            kern_origin: None,
            kroger: None,
            tz: kitchen_brain::DEFAULT_TZ.into(),
        },
    );
    for (m, p) in [("GET", "/api/v1/receipts"), ("GET", "/api/v1/receipts/review"), ("POST", "/api/v1/receipts"), ("GET", "/api/v1/replenish")] {
        let (status, _) = call(&app, m, p, Some(json!({}))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{m} {p}");
    }
}

#[sqlx::test]
async fn listing_and_reading_receipts(pool: PgPool) {
    let app = app(pool.clone());
    let r = post(&app, json!({ "text": fred(3) })).await;
    let id = r["receipts"][0]["id"].as_str().unwrap();
    let (_, all) = call(&app, "GET", "/api/v1/receipts", None).await;
    assert_eq!(all["receipts"][0]["counts"]["lines"], 7);
    let (status, one) = call(&app, "GET", &format!("/api/v1/receipts/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["lines"].as_array().unwrap().len(), 7);
    let (status, _) = call(&app, "GET", &format!("/api/v1/receipts/{}", Uuid::new_v4()), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// Buying rhythm and Tonight.
// ---------------------------------------------------------------------------

/// `n` purchases `every` days apart, the last `last_days_ago` days ago (history written straight
/// into the log, as if it had come from tick-offs and receipts).
async fn history(pool: &PgPool, key: &str, n: i64, every: i64, last_days_ago: i64) {
    let id = item(pool, key).await;
    for i in 0..n {
        let at = Utc::now() - Duration::days(last_days_ago + every * (n - 1 - i));
        sqlx::query("INSERT INTO item_events (item_id, kind, source, at) VALUES ($1, 'BOUGHT', 'receipt', $2)").bind(id).bind(at).execute(pool).await.unwrap();
    }
    sqlx::query("UPDATE items SET stock_state = 'STOCKED' WHERE id = $1").bind(id).execute(pool).await.unwrap();
}

#[sqlx::test]
async fn the_rhythm_says_how_often_and_how_sure_in_days_never_amounts(pool: PgPool) {
    let app = app(pool.clone());
    history(&pool, "coffee", 7, 14, 15).await; // steady, and about time
    history(&pool, "pasta", 4, 10, 2).await; // fairly steady, just bought
    history(&pool, "rice", 2, 30, 5).await; // two purchases: no rhythm yet
    let (status, r) = call(&app, "GET", "/api/v1/replenish", None).await;
    assert_eq!(status, StatusCode::OK);
    let habits = r["habits"].as_array().unwrap();
    assert_eq!(habits.len(), 2, "{r}");
    let coffee = &habits[0];
    assert_eq!((coffee["name"].as_str(), coffee["everyDays"].as_i64(), coffee["confidence"].as_str()), (Some("Coffee"), Some(14), Some("high")));
    assert_eq!((coffee["phase"].as_str(), coffee["suggest"].as_bool()), (Some("due"), Some(true)));
    assert_eq!(coffee["say"], "Usually every ~14 days");
    assert_eq!(habits[1]["phase"], "later");
    assert_eq!(habits[1]["suggest"], false);
    let (_, only) = call(&app, "GET", "/api/v1/replenish?suggest=true", None).await;
    assert_eq!(only["habits"].as_array().unwrap().len(), 1);
    assert!(!r.to_string().contains("quantity"), "no amounts anywhere");
}

#[sqlx::test]
async fn receipts_feed_the_same_rhythm_as_tick_offs(pool: PgPool) {
    let app = app(pool.clone());
    // Four receipts, a week apart: bought, bought, bought, bought -> usually every ~7 days.
    for (i, days) in [28, 21, 14, 7].iter().enumerate() {
        let at = (Utc::now() - Duration::days(*days)).to_rfc3339();
        post(&app, json!({ "retailer": "target", "purchasedAt": at, "text": format!("EGGS 3.29 T\nTC# {}", 100 + i) })).await;
    }
    let (_, r) = call(&app, "GET", "/api/v1/replenish", None).await;
    let eggs = r["habits"].as_array().unwrap().iter().find(|h| h["name"] == "Eggs").unwrap();
    assert_eq!((eggs["everyDays"].as_i64(), eggs["purchases"].as_i64()), (Some(7), Some(4)));
    assert_eq!(eggs["phase"], "due", "a week since the last one, on a steady rhythm: the existing Due rule");
}

/// What Tonight shows, best first.
async fn tonight(app: &Router) -> Vec<String> {
    let (status, t) = call(app, "GET", "/api/v1/tonight", None).await;
    assert_eq!(status, StatusCode::OK);
    t["canMake"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
}

async fn recipe(app: &Router, name: &str, lines: &[&str]) {
    let (status, r) = call(app, "POST", "/api/v1/recipes", Some(json!({ "name": name, "ingredients": lines, "steps": ["Cook it."] }))).await;
    assert_eq!(status, StatusCode::OK, "{r}");
}

/// The order before the tie-breaker (plain `rank`) and after (what Tonight now serves).
async fn before_and_after(pool: &PgPool, app: &Router) -> (Vec<String>, Vec<String>) {
    let catalog = store::catalog(pool).await.unwrap();
    let views = store::recipes(pool).await.unwrap().iter().map(|r| recipes::view(r, &catalog)).collect();
    let before = recipes::rank(views).into_iter().map(|r| r.name).collect();
    (before, tonight(app).await)
}

#[sqlx::test]
async fn tonight_prefers_the_recipe_whose_haves_are_more_certain_when_all_else_is_level(pool: PgPool) {
    let app = app(pool.clone());
    // Level on everything Tonight already counts: each needs one thing, and it is Have.
    recipe(&app, "Arroz con pollo", &["2 cups rice"]).await;
    recipe(&app, "Buttered noodles", &["1 lb pasta"]).await;
    recipe(&app, "Coffee cake", &["1 cup coffee"]).await;
    // Rice was bought every 2 weeks, steadily, and not for 60 days: a Have we can't be sure of.
    history(&pool, "rice", 6, 14, 60).await;
    // Pasta bought yesterday, same rhythm. Coffee the same, 10 days ago.
    history(&pool, "pasta", 6, 14, 1).await;
    history(&pool, "coffee", 6, 14, 10).await;
    let (before, after) = before_and_after(&pool, &app).await;
    println!("BEFORE {before:?}\nAFTER  {after:?}");
    assert_eq!(before, ["Arroz con pollo", "Buttered noodles", "Coffee cake"], "A to Z when level");
    assert_eq!(after, ["Buttered noodles", "Coffee cake", "Arroz con pollo"], "the one resting on the shaky Have goes last");
}

#[sqlx::test]
async fn the_tie_breaker_never_outranks_what_tonight_already_counts(pool: PgPool) {
    let app = app(pool.clone());
    recipe(&app, "Arroz", &["2 cups rice"]).await; // all Have, but the rice is shaky
    recipe(&app, "Bread and eggs", &["4 slices bread", "2 eggs"]).await; // eggs are Out
    history(&pool, "rice", 6, 14, 60).await;
    history(&pool, "bread", 6, 14, 1).await;
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
    let after = tonight(&app).await;
    assert_eq!(after, ["Arroz", "Bread and eggs"], "something missing still loses to a shaky Have");

    // An item no one has rhythm data for is never shaky, and an empty history leaves the order untouched.
    let fresh = app_for_empty(&pool).await;
    assert_eq!(fresh, ["Arroz", "Bread and eggs"]);
}

async fn app_for_empty(pool: &PgPool) -> Vec<String> {
    sqlx::query("DELETE FROM item_events WHERE source = 'receipt'").execute(pool).await.unwrap();
    let (before, after) = before_and_after(pool, &app(pool.clone())).await;
    assert_eq!(before, after);
    after
}

#[sqlx::test]
async fn before_and_after_on_a_synthetic_household(pool: PgPool) {
    let app = app(pool.clone());
    for (name, lines) in [
        ("Chili", &["1 lb rice", "2 cups black beans"][..]),
        ("Fried rice", &["3 cups rice", "2 eggs", "2 tbsp butter"][..]),
        ("Grilled cheese", &["4 slices bread", "4 slices cheddar cheese", "2 tbsp butter"][..]),
        ("Pancakes", &["1 1/2 cups flour", "1 1/4 cups milk", "1 egg", "3 tbsp butter"][..]),
        ("Pasta night", &["1 lb pasta", "garlic"][..]),
        ("Toast", &["2 slices bread", "butter"][..]),
    ] {
        recipe(&app, name, lines).await;
    }
    // Stocked: a mix of recently bought and long overdue by each one's own rhythm.
    history(&pool, "rice", 6, 14, 75).await; // overdue
    history(&pool, "eggs", 8, 7, 2).await;
    history(&pool, "butter", 6, 21, 70).await; // overdue
    history(&pool, "bread", 8, 7, 3).await;
    history(&pool, "cheddar cheese", 5, 14, 5).await;
    history(&pool, "flour", 5, 30, 20).await;
    history(&pool, "milk", 8, 7, 1).await;
    history(&pool, "pasta", 5, 14, 4).await;
    history(&pool, "garlic", 5, 14, 30).await; // overdue
    let (before, after) = before_and_after(&pool, &app).await;
    println!("BEFORE {before:?}\nAFTER  {after:?}");
    assert_ne!(before, after, "the tie-breaker changes this ordering");
    // Same recipes, same counts of everything Tonight already ranks on.
    let mut a = before.clone();
    let mut b = after.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    let shaky = kitchen_brain::replenish::shaky(&store::stats(&pool).await.unwrap());
    assert_eq!(shaky.len(), 3, "rice, butter and garlic");
}

#[sqlx::test]
async fn a_receipt_time_without_an_offset_is_read_in_the_configured_zone(pool: PgPool) {
    // The same receipt text read as Tokyo time (KB_TZ) lands at 17:42 in Tokyo, not in Los Angeles.
    let tokyo = router(
        pool.clone(),
        Config { default_list: "Fred Meyer".into(), web_dir: "web/dist".into(), api_key: None, kern_origin: None, kroger: None, tz: "Asia/Tokyo".into() },
    );
    post(&tokyo, json!({ "text": fred(3) })).await;
    let at = bought(&pool, "eggs").await[0].1;
    let tokyo_local: String = sqlx::query_scalar("SELECT to_char($1 AT TIME ZONE 'Asia/Tokyo', 'HH24:MI')").bind(at).fetch_one(&pool).await.unwrap();
    let la_local: String = sqlx::query_scalar("SELECT to_char($1 AT TIME ZONE 'America/Los_Angeles', 'HH24:MI')").bind(at).fetch_one(&pool).await.unwrap();
    assert_eq!(tokyo_local, "17:42");
    assert_ne!(la_local, "17:42", "the zone came from the configuration, not a built-in");
}

async fn events(pool: &PgPool, key: &str) -> Vec<(String, String)> {
    sqlx::query_as("SELECT e.kind, e.source FROM item_events e JOIN items i ON i.id = e.item_id WHERE i.name_key = $1 ORDER BY e.at, e.id")
        .bind(key)
        .fetch_all(pool)
        .await
        .unwrap()
}

/// A receipt trip as text (with the register's TC#) and the same trip as Kroger purchase-history JSON (its own id).
fn trip_text(days_ago: i64) -> Value {
    let day = (Utc::now() - Duration::days(days_ago)).format("%m/%d/%Y").to_string();
    json!({ "text": format!("FRED MEYER\n{day} 05:42 PM\nTC# 4821 0093 1177 2650\nEGGS 12 CT 3.29 F\nBUTTER 4.29 F\nTOTAL 7.58\n") })
}

fn trip_json(days_ago: i64, id: &str) -> Value {
    let iso = (Utc::now() - Duration::days(days_ago)).format("%Y-%m-%d").to_string();
    json!({ "json": { "data": [{ "receiptId": id, "transactionTime": format!("{iso}T17:45:00-08:00"),
        "items": [{ "upc": "0000000004011", "description": "Eggs", "quantity": 1, "extendedPrice": 3.29 }, { "upc": "0000000004012", "description": "Butter", "quantity": 1, "extendedPrice": 4.29 }] }] } })
}

/// rev2 M1: a purchase is never in the future. A receipt dated hours ahead (a date-only receipt is read as noon) used
/// to become the item's newest event, so a run-out said afterwards and undone at once left a false OUT behind.
#[sqlx::test]
async fn a_receipt_dated_in_the_future_does_not_break_the_ten_minute_undo(pool: PgPool) {
    let app = app(pool.clone());
    let at = (Utc::now() + Duration::hours(3)).to_rfc3339();
    let (s, r) =
        call(&app, "POST", "/api/v1/receipts", Some(json!({ "retailer": "fred_meyer", "purchasedAt": at, "text": "MILK 3.49 F\nEGGS 3.29 F\n" }))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["counts"]["bought"], 2, "{r}");
    let bought = bought(&pool, "milk").await;
    assert!(bought.iter().all(|(_, t)| *t <= Utc::now()), "the BOUGHT is clamped to now: {bought:?}");
    let (s, added) = call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "milk" }))).await;
    assert_eq!(s, StatusCode::OK, "{added}");
    let entry: String =
        sqlx::query_scalar("SELECT e.id::text FROM list_entries e JOIN items i ON i.id = e.item_id WHERE i.name_key = 'milk'").fetch_one(&pool).await.unwrap();
    let (s, _) = call(&app, "DELETE", &format!("/api/v1/entries/{entry}"), None).await;
    assert_eq!(s, StatusCode::OK);
    let ev = events(&pool, "milk").await;
    assert!(!ev.iter().any(|(k, _)| k == "OUT"), "an undo within 10 minutes must leave no OUT row: {ev:?}");
    // The receipt keeps its own stated time.
    let kept: DateTime<Utc> = sqlx::query_scalar("SELECT purchased_at FROM receipts LIMIT 1").fetch_one(&pool).await.unwrap();
    assert!(kept > Utc::now() + Duration::hours(2), "receipts.purchased_at is what the receipt said");
}

/// rev2 M2: the same trip read twice (text and Kroger JSON, different ids) is one purchase.
#[sqlx::test]
async fn the_same_trip_as_text_and_as_kroger_json_is_one_purchase(pool: PgPool) {
    let app = app(pool.clone());
    let (s, a) = call(&app, "POST", "/api/v1/receipts", Some(trip_text(2))).await;
    assert_eq!(s, StatusCode::OK, "{a}");
    let (s, b) = call(&app, "POST", "/api/v1/receipts", Some(trip_json(2, "FM-0123-20261215-0001"))).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    for key in ["eggs", "butter"] {
        let ev = events(&pool, key).await;
        assert_eq!(ev.iter().filter(|(k, _)| k == "BOUGHT").count(), 1, "one trip must be one purchase of {key}: {ev:?}");
    }
}

/// rev2 M2, the other side: a genuinely separate trip (days later, outside the window) still counts.
#[sqlx::test]
async fn a_separate_trip_outside_the_window_is_still_a_purchase(pool: PgPool) {
    let app = app(pool.clone());
    let (s, a) = call(&app, "POST", "/api/v1/receipts", Some(trip_text(6))).await;
    assert_eq!(s, StatusCode::OK, "{a}");
    let (s, b) = call(&app, "POST", "/api/v1/receipts", Some(trip_json(2, "FM-0123-20261215-0002"))).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let ev = events(&pool, "eggs").await;
    assert_eq!(ev.iter().filter(|(k, _)| k == "BOUGHT").count(), 2, "two trips four days apart are two purchases: {ev:?}");
}

/// rev2 M4: a confirm that does not say `remember` saves nothing, so one mistap cannot decide later receipts.
#[sqlx::test]
async fn confirming_with_no_remember_flag_saves_no_alias_and_settles_only_that_line(pool: PgPool) {
    let app = app(pool.clone());
    post(&app, json!({ "text": fred(6) })).await;
    post(&app, json!({ "text": fred(3).replace("TC# 4821 0093 1177 2650", "TC# 5555 6666") })).await;
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let id = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "OATLY OAT MILK").unwrap()["id"].as_str().unwrap().to_string();
    let oat = item(&pool, "oat milk").await;
    let (s, done) = call(&app, "POST", &format!("/api/v1/receipts/lines/{id}/confirm"), Some(json!({ "itemId": oat }))).await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!((done["status"].as_str(), done["alsoSettled"].as_i64()), (Some("bought"), Some(0)));
    assert_eq!(count(&pool, "receipt_aliases").await, 0);
    assert_eq!(bought(&pool, "oat milk").await.len(), 1);
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    assert!(q["lines"].as_array().unwrap().iter().any(|l| l["name"] == "OATLY OAT MILK"), "the other receipt's line still waits");
}

/// rev2 M4: saved answers can be listed and forgotten; after that the same line is asked about again.
#[sqlx::test]
async fn a_saved_answer_can_be_listed_and_forgotten(pool: PgPool) {
    let app = app(pool.clone());
    post(&app, json!({ "text": fred(6) })).await;
    let (_, q) = call(&app, "GET", "/api/v1/receipts/review", None).await;
    let id = q["lines"].as_array().unwrap().iter().find(|l| l["name"] == "OATLY OAT MILK").unwrap()["id"].as_str().unwrap().to_string();
    let oat = item(&pool, "oat milk").await;
    call(&app, "POST", &format!("/api/v1/receipts/lines/{id}/confirm"), Some(json!({ "itemId": oat, "remember": true }))).await;
    let (s, list) = call(&app, "GET", "/api/v1/receipts/aliases", None).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let all = list["aliases"].as_array().unwrap();
    assert!(!all.is_empty() && all.iter().all(|a| a["itemName"] == "Oat Milk" && a["itemId"] == json!(oat)), "{list}");
    let name = all.iter().find(|a| a["kind"] == "name").expect("the printed name is saved");
    let url = |kind: &str, key: &str| format!("/api/v1/receipts/aliases?kind={kind}&key={}", key.replace(' ', "%20").replace(':', "%3A"));
    for a in all {
        let (s, r) = call(&app, "DELETE", &url(a["kind"].as_str().unwrap(), a["key"].as_str().unwrap()), None).await;
        assert_eq!(s, StatusCode::OK, "{r}");
    }
    assert_eq!(count(&pool, "receipt_aliases").await, 0);
    let (s, _) = call(&app, "DELETE", &url("name", name["key"].as_str().unwrap()), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "forgetting twice is a 404");
    // The next receipt with that line is asked about again.
    let again = post(&app, json!({ "text": fred(1).replace("TC# 4821 0093 1177 2650", "TC# 7777 8888") })).await;
    assert_eq!(line(&again, "OATLY OAT MILK")["status"], "pending", "{again}");
}

/// rev2 L2: one purchasedAt cannot date several receipts of a Kroger export.
#[sqlx::test]
async fn one_purchased_at_with_several_receipts_is_refused(pool: PgPool) {
    let app = app(pool.clone());
    let iso = (Utc::now() - Duration::days(2)).format("%Y-%m-%d").to_string();
    let one = |id: &str| json!({ "receiptId": id, "transactionTime": format!("{iso}T17:45:00-08:00"), "items": [{ "upc": "0000000004011", "description": "Eggs", "quantity": 1, "extendedPrice": 3.29 }] });
    let body = json!({ "purchasedAt": iso, "json": { "data": [one("FM-A-0001"), one("FM-B-0002")] } });
    let (s, r) = call(&app, "POST", "/api/v1/receipts", Some(body)).await;
    assert!(s.is_client_error(), "{s} {r}");
    assert_eq!(count(&pool, "receipts").await, 0, "nothing was written");
    // The same export without purchasedAt is fine.
    let (s, r) = call(&app, "POST", "/api/v1/receipts", Some(json!({ "json": { "data": [one("FM-A-0001"), one("FM-B-0002")] } }))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
}

/// A Kroger purchase with a time zone in it is put on the household's day, like the paper receipt of the same trip:
/// 7:30 PM in Portland is already the next day in UTC.
#[sqlx::test]
async fn an_evening_purchase_with_an_offset_is_on_the_households_day(pool: PgPool) {
    let app = app(pool.clone());
    let day = (Utc::now() - Duration::days(3)).date_naive();
    let evening = chrono::NaiveDateTime::new(day + Duration::days(1), chrono::NaiveTime::from_hms_opt(3, 30, 0).unwrap()).and_utc();
    let r = post(&app, json!({ "retailer": "fred meyer", "purchasedAt": evening.to_rfc3339(), "text": "EGGS 3.29 F" })).await;
    assert_eq!(r["counts"]["bought"], 1, "{r}");
    let (on, price): (chrono::NaiveDate, chrono::NaiveDate) =
        sqlx::query_as("SELECT r.day, p.day FROM receipts r JOIN price_observations p ON p.receipt_id = r.id").fetch_one(&pool).await.unwrap();
    assert_eq!((on, price), (day, day), "3:30 UTC is the evening before in the household's zone");
}
