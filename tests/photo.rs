//! Photo receipts end to end: upload -> OCR (a fake tesseract that prints a fixture) -> proposal -> a person's confirm ->
//! purchases, ticked list lines, prices, undo; retention; the optional job runner (a fake one that speaks the contract);
//! and "no duplicates whatever the order" (photo, text and Kroger JSON of one trip, tick-offs, concurrent ingests).
//! Synthetic receipts only.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration as Span, Utc};
use http_body_util::BodyExt;
use kitchen_brain::jobs::{JobError, Jobs};
use kitchen_brain::keys::KeyRing;
use kitchen_brain::scan::{Policy, ScanCfg};
use kitchen_brain::{router_full, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const FRED: &str = include_str!("fixtures/receipts/fred_meyer.txt");

fn cfg() -> Config {
    Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: None,
        kern_origin: None,
        kroger: None,
        tz: kitchen_brain::DEFAULT_TZ.into(),
    }
}

/// A folder for photos and a "tesseract" that prints `text` whatever it is given.
struct Rig {
    dir: PathBuf,
    scan: Arc<ScanCfg>,
}

fn rig(text: &str, jobs: Option<Jobs>, policy: Policy) -> Rig {
    let dir = std::env::temp_dir().join(format!("kb-photo-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("tesseract");
    std::fs::write(dir.join("tesseract.txt"), text).unwrap();
    std::fs::write(&bin, "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo tesseract 5.fake; exit 0; fi\ncat \"$0.txt\"\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = ScanCfg::off();
    c.dir = Some(dir.join("photos"));
    c.tesseract = bin.to_string_lossy().to_string();
    c.jobs = jobs;
    c.policy = policy;
    c.model_wait = Duration::from_secs(2);
    Rig { dir, scan: Arc::new(c) }
}

impl Rig {
    fn app(&self, pool: PgPool) -> Router {
        router_full(pool, cfg(), KeyRing::default(), self.scan.clone())
    }
    fn photos(&self) -> usize {
        std::fs::read_dir(self.dir.join("photos")).map(|d| d.filter(|e| e.as_ref().is_ok_and(|e| e.file_type().unwrap().is_file())).count()).unwrap_or(0)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A picture the decoder accepts: dark bars like lines of text on pale paper.
fn png() -> Vec<u8> {
    let mut g = image::GrayImage::from_pixel(700, 900, image::Luma([225]));
    for row in 0..28u32 {
        for y in (20 + row * 30)..(30 + row * 30) {
            for x in 40..660u32 {
                if (x / 6) % 3 != 0 {
                    g.put_pixel(x, y, image::Luma([40]));
                }
            }
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(g).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-who", "Sam");
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn put_photo(app: &Router, id: Uuid, bytes: Vec<u8>) -> (StatusCode, Value) {
    let req = Request::builder().method("PUT").uri(format!("/api/v1/receipts/scans/{id}")).header("content-type", "image/png").header("x-who", "Sam");
    let res = app.clone().oneshot(req.body(Body::from(bytes)).unwrap()).await.unwrap();
    let status = res.status();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// Upload and wait until the scan is ready (or failed); returns its view.
async fn scan(app: &Router, id: Uuid) -> Value {
    let (s, _) = put_photo(app, id, png()).await;
    assert!(s == StatusCode::ACCEPTED || s == StatusCode::OK, "{s}");
    for _ in 0..200 {
        let (_, v) = call(app, "GET", &format!("/api/v1/receipts/scans/{id}"), None).await;
        if v["state"] == "ready" || v["state"] == "failed" {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("scan never finished");
}

/// The household's calendar day `days_ago` days back (Pacific; 8 h behind UTC, never later than the real local day).
/// The fixture receipt is rung up at 5:42 PM local, so a UTC date would put it in the future every evening after 4 PM.
fn household_day(days_ago: i64) -> DateTime<Utc> {
    Utc::now() - Span::hours(8) - Span::days(days_ago)
}

fn fred(days_ago: i64) -> String {
    FRED.replace("12/14/2026", &household_day(days_ago).format("%m/%d/%Y").to_string())
}

async fn item(pool: &PgPool, key: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM items WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

async fn bought(pool: &PgPool, key: &str) -> Vec<(String, DateTime<Utc>)> {
    sqlx::query_as("SELECT e.source, e.at FROM item_events e JOIN items i ON i.id = e.item_id WHERE i.name_key = $1 AND e.kind = 'BOUGHT' ORDER BY e.at, e.id")
        .bind(key)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn state(pool: &PgPool, key: &str) -> String {
    sqlx::query_scalar("SELECT stock_state FROM items WHERE name_key = $1").bind(key).fetch_one(pool).await.unwrap()
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}")).fetch_one(pool).await.unwrap()
}

fn pline<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["proposal"]["lines"].as_array().unwrap().iter().find(|l| l["name"] == name).unwrap_or_else(|| panic!("no line {name}: {}", v["proposal"]))
}

/// Answers that accept what the proposal matched with certainty and ignore the rest.
fn accept_certain(v: &Value) -> Value {
    let lines: Vec<Value> = v["proposal"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| match (l["certain"].as_bool(), l["item"]["id"].as_str()) {
            (Some(true), Some(id)) => json!({ "n": l["n"], "action": "item", "itemId": id }),
            _ => json!({ "n": l["n"], "action": "ignore" }),
        })
        .collect();
    json!({ "lines": lines })
}

#[sqlx::test]
async fn capture_says_whether_photos_can_be_taken(pool: PgPool) {
    let off = router_full(pool.clone(), cfg(), KeyRing::default(), Arc::new(ScanCfg::off()));
    let (s, v) = call(&off, "GET", "/api/v1/receipts/capture", None).await;
    assert_eq!((s, v["enabled"].clone(), v["reason"].clone()), (StatusCode::OK, json!(false), json!("no image folder")));
    assert_eq!(put_photo(&off, Uuid::new_v4(), png()).await.0, StatusCode::SERVICE_UNAVAILABLE);
    let r = rig("x", None, Policy::Off);
    let (_, v) = call(&r.app(pool), "GET", "/api/v1/receipts/capture", None).await;
    assert_eq!(v["enabled"], true, "{v}");
    assert_eq!(v["maxBytes"], 12 * 1024 * 1024);
}

#[sqlx::test]
async fn a_photo_becomes_a_proposal_and_nothing_changes_until_confirm(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let before = count(&pool, "item_events").await;
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    assert_eq!(v["state"], "ready", "{v}");
    assert_eq!(v["step"], "Ready to check");
    let p = &v["proposal"];
    assert_eq!(p["retailer"], "fred_meyer");
    assert_eq!(p["totalCents"], 3410);
    assert_eq!(
        p["checks"],
        json!({ "store": "ok", "date": "ok", "arithmetic": "off" }),
        "the printed subtotal is 33.29 and the lines add to 30.44 + 2 x 4.29: {p}"
    );
    assert_eq!(p["model"], "off");
    let milk = pline(&v, "BANANAS");
    assert_eq!((milk["certain"].clone(), milk["item"]["name"].clone(), milk["item"]["how"].clone()), (json!(true), json!("Banana"), json!("name")));
    assert_eq!(pline(&v, "KRO PAPER TWL")["certain"], false);
    assert!(!pline(&v, "OATLY OAT MILK")["candidates"].as_array().unwrap().is_empty(), "suggestions for the uncertain ones");
    assert_eq!(count(&pool, "item_events").await, before, "a proposal changes nothing");
    assert_eq!(count(&pool, "receipts").await, 0);
    assert_eq!(r.photos(), 1, "the photo is kept while it waits");
    // Same id again: the same scan, nothing read twice.
    let (s, again) = put_photo(&app, id, png()).await;
    assert_eq!((s, again["id"].clone()), (StatusCode::OK, json!(id)));
    assert_eq!(count(&pool, "receipt_scans").await, 1);
    // The list the phone resumes from.
    let (_, l) = call(&app, "GET", "/api/v1/receipts/scans", None).await;
    assert_eq!(l["scans"][0]["id"], json!(id));
}

#[sqlx::test]
async fn bad_uploads_are_refused(pool: PgPool) {
    let r = rig("x", None, Policy::Off);
    let app = r.app(pool.clone());
    assert_eq!(put_photo(&app, Uuid::new_v4(), b"GIF89a....".to_vec()).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(put_photo(&app, Uuid::new_v4(), vec![0u8; 13 * 1024 * 1024]).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(count(&pool, "receipt_scans").await, 0);
    assert_eq!(r.photos(), 0);
    // A picture that is not a receipt (no text) fails with a sentence, and keeps nothing readable.
    let blank = rig("   ", None, Policy::Off);
    let v = scan(&blank.app(pool), Uuid::new_v4()).await;
    assert_eq!((v["state"].clone(), v["error"].as_str().is_some()), (json!("failed"), true));
}

#[sqlx::test]
async fn confirming_buys_ticks_the_list_records_prices_and_deletes_the_photo(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    // Milk and eggs are on the list (we ran out): the receipt ticks them.
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
    sqlx::query("UPDATE item_events SET at = now() - interval '5 days'").execute(&pool).await.unwrap();
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    assert_eq!(pline(&v, "EGGS")["onList"]["list"], "Fred Meyer");
    let mut body = accept_certain(&v);
    // The oat milk is a thing we buy: a person makes it an item; the paper towels are the existing Paper towels.
    let oat = pline(&v, "OATLY OAT MILK")["n"].clone();
    if let Some(l) = body["lines"].as_array_mut().unwrap().iter_mut().find(|l| l["n"] == oat) {
        *l = json!({ "n": oat, "action": "new", "itemName": "Oat milk", "remember": true });
    }
    let (s, c) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(body.clone())).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["counts"]["bought"], 5, "{c}");
    assert_eq!(c["counts"]["created"], 1);
    assert!(c["ticked"].as_array().unwrap().iter().any(|n| n == "Eggs"), "{c}");
    assert!(c["stocked"].as_array().unwrap().iter().any(|n| n == "Oat Milk"), "{c}");
    assert_eq!(state(&pool, "eggs").await, "STOCKED");
    let (checked, n): (bool, i64) =
        sqlx::query_as("SELECT bool_and(checked), count(*) FROM list_entries WHERE item_id = (SELECT id FROM items WHERE name_key = 'eggs')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((checked, n), (true, 1), "ticked, not removed");
    assert_eq!(bought(&pool, "eggs").await.len(), 1, "this receipt's purchase");
    assert_eq!(bought(&pool, "oat milk").await.len(), 1);
    assert_eq!(r.photos(), 0, "the photo is deleted once confirmed");
    let (path, text): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT image_path, ocr_text FROM receipt_scans WHERE id = $1").bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!((path, text), (None, None), "the photo and the OCR text are gone once confirmed");
    let kept: Option<Value> = sqlx::query_scalar("SELECT proposal FROM receipt_scans WHERE id = $1").bind(id).fetch_one(&pool).await.unwrap();
    assert!(kept.is_some(), "the proposal stays so an undone receipt can be checked again");
    // Prices by item, store and day.
    let eggs = item(&pool, "eggs").await;
    let (_, pr) = call(&app, "GET", &format!("/api/v1/items/{eggs}/prices"), None).await;
    assert_eq!((pr["prices"][0]["cents"].clone(), pr["prices"][0]["retailer"].clone()), (json!(329), json!("fred_meyer")), "{pr}");
    // Remembered: the next oat milk line is certain.
    let (_, al) = call(&app, "GET", "/api/v1/receipts/aliases", None).await;
    assert!(al["aliases"].as_array().unwrap().iter().any(|a| a["itemName"] == "Oat Milk"));
    // Confirming again answers the same and changes nothing.
    let (_, again) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(body)).await;
    assert_eq!(again["duplicate"], true);
    assert_eq!(bought(&pool, "eggs").await.len(), 1);
    // A discard of a confirmed scan is refused: undo the receipt instead.
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/discard"), None).await.0, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn undo_takes_the_receipt_back_completely(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "butter" }))).await;
    sqlx::query("UPDATE item_events SET at = now() - interval '5 days'").execute(&pool).await.unwrap();
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    let before = (state(&pool, "butter").await, count(&pool, "item_events").await);
    let (_, c) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(accept_certain(&v))).await;
    assert_eq!(state(&pool, "butter").await, "STOCKED");
    let rid = c["receiptId"].as_str().unwrap();
    let (s, u) = call(&app, "POST", &format!("/api/v1/receipts/{rid}/undo"), None).await;
    assert_eq!((s, u["counts"]["bought"].clone()), (StatusCode::OK, json!(4)), "{u}");
    assert_eq!((state(&pool, "butter").await, count(&pool, "item_events").await), before.clone(), "stock and history are as before");
    let still: bool = sqlx::query_scalar("SELECT NOT checked FROM list_entries WHERE item_id = (SELECT id FROM items WHERE name_key = 'butter')")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(still, "the line is back on the list, unticked");
    assert_eq!((count(&pool, "receipts").await, count(&pool, "price_observations").await), (0, 0));
    let (_, again) = call(&app, "GET", &format!("/api/v1/receipts/scans/{id}"), None).await;
    assert_eq!(again["state"], "ready", "it can be checked again");
    // ...and confirmed again, one purchase.
    call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(accept_certain(&again))).await;
    assert_eq!(bought(&pool, "butter").await.len(), 1);
}

#[sqlx::test]
async fn discard_deletes_the_photo_and_the_reading(pool: PgPool) {
    let r = rig(&fred(1), None, Policy::Off);
    let app = r.app(pool.clone());
    let id = Uuid::new_v4();
    scan(&app, id).await;
    assert_eq!(r.photos(), 1);
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/discard"), None).await.0, StatusCode::OK);
    assert_eq!(r.photos(), 0);
    let (t, p): (Option<String>, Option<Value>) =
        sqlx::query_as("SELECT ocr_text, proposal FROM receipt_scans WHERE id = $1").bind(id).fetch_one(&pool).await.unwrap();
    assert!(t.is_none() && p.is_none());
    assert_eq!(call(&app, "GET", &format!("/api/v1/receipts/scans/{id}"), None).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn old_unconfirmed_photos_expire(pool: PgPool) {
    let r = rig(&fred(1), None, Policy::Off);
    let app = r.app(pool.clone());
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    scan(&app, a).await;
    scan(&app, b).await;
    sqlx::query("UPDATE receipt_scans SET created_at = now() - interval '8 days' WHERE id = $1").bind(a).execute(&pool).await.unwrap();
    assert_eq!(kitchen_brain::scan::sweep(&pool).await.unwrap(), 1);
    assert_eq!(r.photos(), 1, "only the old one went");
    let st: String = sqlx::query_scalar("SELECT state FROM receipt_scans WHERE id = $1").bind(a).fetch_one(&pool).await.unwrap();
    assert_eq!(st, "discarded");
}

#[sqlx::test]
async fn choosing_an_item_searches_the_catalog(pool: PgPool) {
    let r = rig("x", None, Policy::Off);
    let app = r.app(pool);
    let (_, v) = call(&app, "GET", "/api/v1/receipts/items?q=butt", None).await;
    assert!(v["items"].as_array().unwrap().iter().any(|i| i["name"] == "Butter"), "{v}");
    let (_, none) = call(&app, "GET", "/api/v1/receipts/items?q=zzzzqq", None).await;
    assert_eq!(none["items"].as_array().unwrap().len(), 0);
    let (_, top) = call(&app, "GET", "/api/v1/receipts/items", None).await;
    assert!(top["items"].as_array().unwrap().len() <= 20);
}

// ---------------------------------------------------------------------------
// No duplicates, whatever the order.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Photo,
    Text,
    Json,
}

/// One trip, read three ways; Kroger JSON uses the same two items the text has as exact names.
async fn ingest(app: &Router, r: &Rig, src: Source, days_ago: i64) {
    match src {
        Source::Photo => {
            // The photo of the same paper, misread a little: no receipt id at all, and a different line.
            let text = fred(days_ago).replace("TC# 4821 0093 1177 2650\n", "");
            std::fs::write(r.dir.join("tesseract.txt"), text).unwrap();
            let id = Uuid::new_v4();
            let v = scan(app, id).await;
            let (s, c) = call(app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(accept_certain(&v))).await;
            assert_eq!(s, StatusCode::OK, "{c}");
        }
        Source::Text => {
            let (s, c) = call(app, "POST", "/api/v1/receipts", Some(json!({ "text": fred(days_ago) }))).await;
            assert_eq!(s, StatusCode::OK, "{c}");
        }
        Source::Json => {
            // Same trip as Kroger exports it: its own id, another description for the same things.
            let day = household_day(days_ago).format("%Y-%m-%dT17:42:00-08:00").to_string();
            let j = json!({ "receiptId": "FM-OTHER-1", "transactionTime": day, "location": { "chain": "FRED MEYER" }, "items": [
                { "description": "BANANAS", "quantity": 1, "extendedPrice": 0.96 }, { "description": "EGGS", "quantity": 1, "extendedPrice": 3.29 },
                { "description": "BUTTER", "quantity": 2, "extendedPrice": 8.58 }, { "description": "CHEDDAR CHEESE", "quantity": 1, "extendedPrice": 4.49 } ] });
            let (s, c) = call(app, "POST", "/api/v1/receipts", Some(json!({ "json": j }))).await;
            assert_eq!(s, StatusCode::OK, "{c}");
        }
    }
}

fn permutations(items: Vec<Source>) -> Vec<Vec<Source>> {
    if items.len() <= 1 {
        return vec![items];
    }
    let mut out = vec![];
    for i in 0..items.len() {
        let mut rest = items.clone();
        let one = rest.remove(i);
        for mut p in permutations(rest) {
            p.insert(0, one);
            out.push(p);
        }
    }
    out
}

#[sqlx::test]
async fn one_trip_is_one_purchase_in_every_order_of_photo_text_json_and_tick(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let keys = ["banana", "eggs", "cheddar cheese", "butter"];
    // Every order of the three sources, with a list tick-off before, between or after (or none).
    for order in permutations(vec![Source::Photo, Source::Text, Source::Json]) {
        for tick_at in [None, Some(0usize), Some(1), Some(3)] {
            sqlx::query("DELETE FROM receipt_scans").execute(&pool).await.unwrap();
            sqlx::query("DELETE FROM receipts").execute(&pool).await.unwrap();
            sqlx::query("DELETE FROM item_events").execute(&pool).await.unwrap();
            sqlx::query("DELETE FROM list_entries").execute(&pool).await.unwrap();
            sqlx::query("UPDATE items SET stock_state = 'UNKNOWN', last_bought_at = NULL").execute(&pool).await.unwrap();
            // We ran out of eggs (yesterday), so it is on the list; the shopper ticks it in the store at some point.
            call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
            sqlx::query("UPDATE item_events SET at = now() - interval '3 days'").execute(&pool).await.unwrap();
            let tick = |a: Router| async move {
                let (_, l) = call(&a, "GET", "/api/v1/lists", None).await;
                let fm = l.as_array().unwrap().iter().find(|x| x["name"] == "Fred Meyer").unwrap()["id"].as_str().unwrap().to_string();
                let (_, full) = call(&a, "GET", &format!("/api/v1/lists/{fm}"), None).await;
                if let Some(e) = full["items"].as_array().unwrap().iter().find(|e| e["name"] == "Eggs" && e["checked"] == false) {
                    call(&a, "PATCH", &format!("/api/v1/entries/{}", e["id"].as_str().unwrap()), Some(json!({ "checked": true }))).await;
                }
            };
            for (i, src) in order.iter().enumerate() {
                if tick_at == Some(i) {
                    tick(app.clone()).await;
                }
                ingest(&app, &r, *src, 0).await;
            }
            if tick_at == Some(3) {
                tick(app.clone()).await;
            }
            for k in keys {
                let n = bought(&pool, k).await.iter().filter(|(_, at)| *at > Utc::now() - Span::days(3)).count();
                assert_eq!(n, 1, "{k}: order {order:?}, tick {tick_at:?}");
                assert_eq!(state(&pool, k).await, "STOCKED", "{k}: order {order:?}, tick {tick_at:?}");
            }
            let open: i64 = sqlx::query_scalar("SELECT count(*) FROM list_entries WHERE NOT checked").fetch_one(&pool).await.unwrap();
            assert_eq!(open, 0, "nothing bought is still wanted: order {order:?}, tick {tick_at:?}");
        }
    }
}

#[sqlx::test]
async fn concurrent_ingests_of_one_receipt_with_and_without_its_id_make_one(pool: PgPool) {
    let r = rig("x", None, Policy::Off);
    let app = r.app(pool.clone());
    let with_id = fred(2);
    let without = with_id.replace("TC# 4821 0093 1177 2650\n", "");
    let mut tasks = vec![];
    for i in 0..8 {
        let a = app.clone();
        let text = if i % 2 == 0 { with_id.clone() } else { without.clone() };
        tasks.push(tokio::spawn(async move { call(&a, "POST", "/api/v1/receipts", Some(json!({ "text": text }))).await }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap().0, StatusCode::OK);
    }
    assert_eq!(count(&pool, "receipts").await, 1, "one receipt");
    for k in ["banana", "eggs", "butter"] {
        assert_eq!(bought(&pool, k).await.len(), 1, "{k}");
    }
}

#[sqlx::test]
async fn a_tick_after_a_receipt_and_a_manual_bought_after_an_older_one_add_nothing(pool: PgPool) {
    let r = rig("x", None, Policy::Off);
    let app = r.app(pool.clone());
    // The receipt is from 5 hours ago: eggs were bought then.
    let at = (Utc::now() - Span::hours(5)).to_rfc3339();
    call(&app, "POST", "/api/v1/receipts", Some(json!({ "retailer": "fred meyer", "purchasedAt": at, "text": "EGGS 3.29 F\nBUTTER 4.29 F\nTC# 77" }))).await;
    assert_eq!(bought(&pool, "eggs").await.len(), 1);
    // Someone puts eggs on the list by mistake from an old unticked line, then ticks it: still one purchase.
    let eggs = item(&pool, "eggs").await;
    let list: Uuid = sqlx::query_scalar("SELECT id FROM lists WHERE name = 'Fred Meyer'").fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO list_entries (list_id, item_id) VALUES ($1, $2)").bind(list).bind(eggs).execute(&pool).await.unwrap();
    let e: Uuid = sqlx::query_scalar("SELECT id FROM list_entries WHERE item_id = $1").bind(eggs).fetch_one(&pool).await.unwrap();
    call(&app, "PATCH", &format!("/api/v1/entries/{e}"), Some(json!({ "checked": true }))).await;
    assert_eq!(bought(&pool, "eggs").await.len(), 1, "the tick is that trip");
    // Un-ticking never deletes the receipt's purchase.
    call(&app, "PATCH", &format!("/api/v1/entries/{e}"), Some(json!({ "checked": false }))).await;
    assert_eq!(bought(&pool, "eggs").await.len(), 1);
    // L1: the Pantry's "Bought" after the receipt's purchase (older than 10 minutes) is the same trip.
    call(&app, "POST", &format!("/api/v1/stock/{}", item(&pool, "butter").await), Some(json!({ "state": "BOUGHT" }))).await;
    assert_eq!(bought(&pool, "butter").await.len(), 1, "no second purchase for the same trip");
    // But a purchase after a later run-out is a purchase.
    call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "butter" }))).await;
    let l: Uuid =
        sqlx::query_scalar("SELECT id FROM list_entries WHERE item_id = $1 AND NOT checked").bind(item(&pool, "butter").await).fetch_one(&pool).await.unwrap();
    call(&app, "PATCH", &format!("/api/v1/entries/{l}"), Some(json!({ "checked": true }))).await;
    assert_eq!(bought(&pool, "butter").await.len(), 2);
}

// ---------------------------------------------------------------------------
// The optional job runner (a fake that speaks the contract).
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum Mode {
    Answer(Value),
    Hang,
    Fail,
    /// Paused for a voice turn on the first look, then finished.
    SuspendThen(Value),
    /// `POST /v1/jobs` is refused with 422 and this body (kern-jobs: no approved model for the kind).
    Refuse422(Value),
    /// `POST /v1/jobs` is refused with 503 (queue full).
    Busy503,
    /// Accepted, then held queued for this `waiting` reason for ever (voice, window, memory, no_approved_model...).
    Queued(&'static str),
    /// Accepted, then frozen for a voice turn for ever.
    Frozen,
    /// Accepted, then failed with this `errorCode`.
    FailedWith(&'static str),
}

#[derive(Clone)]
struct Fake {
    mode: Mode,
    log: Arc<Mutex<Vec<String>>>,
}

async fn fake_runner(mode: Mode) -> (String, Arc<Mutex<Vec<String>>>) {
    let log = Arc::new(Mutex::new(vec![]));
    let st = Fake { mode, log: log.clone() };
    async fn submit(State(s): State<Fake>, headers: axum::http::HeaderMap, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
        if headers.get("authorization").and_then(|h| h.to_str().ok()) != Some("Bearer test-token") {
            return (StatusCode::UNAUTHORIZED, Json(json!({})));
        }
        s.log.lock().unwrap().push(format!("POST {} {} deadline={}", b["kind"], b["input"]["text"].as_str().map(str::len).unwrap_or(0), b["deadlineSecs"]));
        match &s.mode {
            Mode::Refuse422(body) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(body.clone())),
            Mode::Busy503 => return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": "queue is full" }))),
            _ => {}
        }
        (StatusCode::ACCEPTED, Json(json!({ "id": "job-1", "state": "queued" })))
    }
    async fn status(State(s): State<Fake>, AxPath(_id): AxPath<String>) -> Json<Value> {
        let looks = {
            let mut log = s.log.lock().unwrap();
            log.push("GET".into());
            log.iter().filter(|l| *l == "GET").count()
        };
        Json(match &s.mode {
            Mode::SuspendThen(_) if looks == 1 => json!({ "id": "job-1", "state": "suspended", "result": null, "error": null }),
            Mode::SuspendThen(v) => json!({ "id": "job-1", "state": "done", "result": v, "error": null }),
            Mode::Answer(v) => json!({ "id": "job-1", "state": "done", "result": v, "error": null }),
            Mode::Hang => json!({ "id": "job-1", "state": "running", "result": null, "error": null }),
            Mode::Fail => json!({ "id": "job-1", "state": "failed", "result": null, "error": "model crashed" }),
            Mode::Queued(why) => {
                json!({ "id": "job-1", "state": "queued", "result": null, "error": null, "errorCode": null, "waiting": why, "waitingDetail": "test" })
            }
            Mode::Frozen => json!({ "id": "job-1", "state": "suspended", "result": null, "error": null }),
            Mode::FailedWith(code) => json!({ "id": "job-1", "state": "failed", "result": null, "error": "it went wrong", "errorCode": code }),
            Mode::Refuse422(_) | Mode::Busy503 => json!({}),
        })
    }
    async fn cancel(State(s): State<Fake>, AxPath(_id): AxPath<String>) -> StatusCode {
        s.log.lock().unwrap().push("DELETE".into());
        StatusCode::OK
    }
    let app = Router::new()
        .route("/v1/jobs", post(submit))
        .route("/v1/jobs/{id}", get(status).delete(cancel))
        .route("/v1/health", get(|| async { "ok" }))
        .with_state(st);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, log)
}

/// A receipt whose lines the parser cannot read at all (every price is garbled), so there is something for a model to add.
const GARBLED: &str =
    "FRED MEYER\nTC# 9911\n\nBANANAS               O.96 F\nEGGS 12 CT            3.29 F\nBUTTER                8.58 F\nTOTAL                 12.83\n";

fn model_answer(day: &str) -> Value {
    json!({ "merchant": "Fred Meyer", "purchasedAt": day, "subtotal": null, "total": 12.83,
        "lines": [ { "text": "BANANAS               O.96 F", "name": "BANANAS", "qty": 1, "unitPrice": 0.96, "total": 0.96 },
                   { "text": "EGGS 12 CT 3.29 F", "name": "EGGS", "qty": 1, "unitPrice": 3.29, "total": 3.29 },
                   { "text": "CAVIAR 99.00", "name": "CAVIAR", "qty": 1, "unitPrice": 99.0, "total": 99.0 } ] })
}

#[sqlx::test]
async fn the_model_fills_gaps_but_every_field_is_checked_and_it_never_makes_a_certain_match(pool: PgPool) {
    let day = (Utc::now() - Span::days(2)).format("%Y-%m-%d").to_string();
    let (url, log) = fake_runner(Mode::Answer(model_answer(&day))).await;
    let r = rig(GARBLED, Jobs::new(&url, "test-token"), Policy::Auto);
    let app = r.app(pool.clone());
    let v = scan(&app, Uuid::new_v4()).await;
    assert_eq!(v["state"], "ready", "{v}");
    let p = &v["proposal"];
    assert_eq!(p["model"], "used");
    assert!(p["purchasedAt"].is_null(), "the paper prints no date, so the model's date is not taken: {p}");
    assert_eq!(p["checks"]["date"], "missing");
    assert!(log.lock().unwrap().iter().any(|l| l.starts_with("POST")), "the runner was asked");
    assert!(!p["lines"].as_array().unwrap().iter().any(|l| l["name"] == "CAVIAR"), "an invented line is dropped: {p}");
    let eggs = pline(&v, "EGGS");
    assert_eq!(eggs["priceCents"], 329);
}

/// A voice turn pauses the model mid-receipt: the job is still pending, not cancelled, and its answer is used.
/// kern-jobs refuses deadlines under 60 s, so the deadline asked for is never below that (e2e s2 observations 1-2).
#[sqlx::test]
async fn a_job_paused_for_voice_is_waited_for_not_cancelled(pool: PgPool) {
    let day = (Utc::now() - Span::days(2)).format("%Y-%m-%d").to_string();
    let (url, log) = fake_runner(Mode::SuspendThen(model_answer(&day))).await;
    let r = rig(GARBLED, Jobs::new(&url, "test-token"), Policy::Auto);
    let v = scan(&r.app(pool), Uuid::new_v4()).await;
    assert_eq!(v["state"], "ready", "{v}");
    assert_eq!(v["proposal"]["model"], "used", "{v}");
    let log = log.lock().unwrap();
    assert!(!log.iter().any(|l| l == "DELETE"), "a paused job is not cancelled: {log:?}");
    let posted = log.iter().find(|l| l.starts_with("POST")).unwrap();
    let deadline: u64 = posted.rsplit("deadline=").next().unwrap().parse().unwrap();
    assert!(deadline >= 60, "kern-jobs refuses deadlines under a minute: {posted}");
}

#[sqlx::test]
async fn a_missing_slow_failing_or_unauthorised_runner_changes_nothing(pool: PgPool) {
    let text =
        "FRED MEYER\nTC# 9911\n\nBANANAS               0.96 F\nEGGS 12 CT            3.29 F\nBUTTER                8.58 F\nTOTAL                 12.83\n";
    // No date printed, so "auto" asks the runner; every way it can fail leaves the deterministic reading.
    let (hang_url, hang_log) = fake_runner(Mode::Hang).await;
    let (fail_url, _) = fake_runner(Mode::Fail).await;
    for (jobs, expect) in [
        (Jobs::new("http://127.0.0.1:1", "test-token"), "failed"),
        (Jobs::new(&fail_url, "test-token"), "failed"),
        (Jobs::new(&fail_url, "wrong-token"), "failed"),
        (Jobs::new(&hang_url, "test-token"), "failed"),
        (None, "off"),
    ] {
        let r = rig(text, jobs, Policy::Auto);
        let started = std::time::Instant::now();
        let v = scan(&r.app(pool.clone()), Uuid::new_v4()).await;
        assert_eq!(v["state"], "ready", "{v}");
        assert_eq!(v["proposal"]["model"], expect);
        assert_eq!(v["proposal"]["lines"].as_array().unwrap().len(), 3, "the deterministic lines stand");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    assert!(hang_log.lock().unwrap().iter().any(|l| l == "DELETE"), "a job that is too slow is cancelled");
}

const NO_DATE: &str =
    "FRED MEYER\nTC# 9911\n\nBANANAS               0.96 F\nEGGS 12 CT            3.29 F\nBUTTER                8.58 F\nTOTAL                 12.83\n";

fn calls(log: &Arc<Mutex<Vec<String>>>, what: &str) -> usize {
    log.lock().unwrap().iter().filter(|l| l.starts_with(what)).count()
}

/// kern-jobs (s3b) answers 422 `no_approved_model` when no local model is approved for receipts. KB asks once, never polls,
/// never claims the model helped, and the person sees the same deterministic reading (and no error) as with no runner.
#[sqlx::test]
async fn no_approved_model_is_asked_once_and_the_deterministic_reading_stands(pool: PgPool) {
    let body =
        json!({ "error": "no model is assigned to receipt_extract: use the deterministic path", "code": "no_approved_model", "kind": "receipt_extract" });
    let (url, log) = fake_runner(Mode::Refuse422(body)).await;
    let r = rig(NO_DATE, Jobs::new(&url, "test-token"), Policy::Auto);
    let started = std::time::Instant::now();
    let v = scan(&r.app(pool.clone()), Uuid::new_v4()).await;
    assert_eq!(v["state"], "ready", "{v}");
    assert_eq!(v["proposal"]["model"], "failed", "the model did not help, and the record says so");
    assert_eq!(v["proposal"]["lines"].as_array().unwrap().len(), 3, "the deterministic lines stand");
    assert!(v["error"].is_null(), "the person is not shown an error for a runner with nothing approved: {v}");
    assert_eq!((calls(&log, "POST"), calls(&log, "GET"), calls(&log, "DELETE")), (1, 0, 0), "asked once, nothing to poll or cancel: {:?}", log.lock().unwrap());
    assert!(started.elapsed() < Duration::from_secs(10), "no waiting out the clock for a job that cannot exist");
}

/// The same answer straight from the client: typed, never an Ok, and the same for a queue that is full.
#[tokio::test]
async fn the_client_types_refusals_and_never_retries_them() {
    let wait = Duration::from_secs(5);
    let id = Uuid::new_v4();
    let (url, log) = fake_runner(Mode::Refuse422(json!({ "code": "no_approved_model", "kind": "receipt_extract" }))).await;
    assert_eq!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, wait).await, Err(JobError::NoApprovedModel));
    assert_eq!(calls(&log, "POST"), 1);
    // A 422 for any other reason is a failure, not "no model".
    let (url, _) = fake_runner(Mode::Refuse422(json!({ "error": "nope" }))).await;
    assert!(matches!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, wait).await, Err(JobError::Failed(_))));
    let (url, log) = fake_runner(Mode::Busy503).await;
    assert_eq!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, wait).await, Err(JobError::Busy));
    assert_eq!((calls(&log, "POST"), calls(&log, "GET")), (1, 0));
    let (url, _) = fake_runner(Mode::Hang).await;
    assert_eq!(Jobs::new(&url, "wrong-token").unwrap().receipt_extract("x", id, wait).await, Err(JobError::Unavailable));
}

/// A job kern-jobs keeps on hold (voice turn, quiet period, window, memory...) or freezes is waited for within OUR limit,
/// then cancelled and reported as held. It is never "used", and nothing asks again.
#[tokio::test]
async fn a_held_or_frozen_job_ends_at_our_wait_as_held_and_is_cancelled() {
    let id = Uuid::new_v4();
    for mode in [Mode::Queued("voice"), Mode::Queued("window"), Mode::Queued("memory"), Mode::Frozen] {
        let want = match &mode {
            Mode::Queued(w) => w.to_string(),
            _ => "voice".to_string(),
        };
        let (url, log) = fake_runner(mode).await;
        let started = std::time::Instant::now();
        let got = Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, Duration::from_secs(2)).await;
        assert_eq!(got, Err(JobError::Held(want)));
        assert!(started.elapsed() >= Duration::from_secs(2) && started.elapsed() < Duration::from_secs(6), "bounded by our own wait: {:?}", started.elapsed());
        assert_eq!((calls(&log, "POST"), calls(&log, "DELETE")), (1, 1), "one ask, one cancel: {:?}", log.lock().unwrap());
    }
    // Plain queue wait is just slow, not a hold.
    let (url, _) = fake_runner(Mode::Queued("queue")).await;
    assert_eq!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, Duration::from_secs(1)).await, Err(JobError::TooSlow));
}

/// A queued job that can never run (the registry changed after it queued) stops the wait at once and is cancelled.
#[tokio::test]
async fn a_queued_job_that_can_never_run_stops_the_wait_at_once() {
    let id = Uuid::new_v4();
    for (mode, want) in [(Mode::Queued("no_approved_model"), JobError::NoApprovedModel), (Mode::FailedWith("no_approved_model"), JobError::NoApprovedModel)] {
        let finished = matches!(mode, Mode::FailedWith(_));
        let (url, log) = fake_runner(mode).await;
        let started = std::time::Instant::now();
        assert_eq!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, Duration::from_secs(30)).await, Err(want));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!((calls(&log, "GET"), calls(&log, "DELETE")), (1, if finished { 0 } else { 1 }), "{:?}", log.lock().unwrap());
    }
    let (url, log) = fake_runner(Mode::Queued("model_unhealthy")).await;
    assert!(matches!(Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, Duration::from_secs(30)).await, Err(JobError::Failed(_))));
    assert_eq!(calls(&log, "DELETE"), 1);
    // Any other failure code ends the wait with a failure that carries kern-jobs' code (log only).
    let (url, _) = fake_runner(Mode::FailedWith("deadline_exceeded")).await;
    match Jobs::new(&url, "test-token").unwrap().receipt_extract("x", id, Duration::from_secs(30)).await {
        Err(JobError::Failed(why)) => assert!(why.starts_with("deadline_exceeded"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[sqlx::test]
async fn a_clean_reading_does_not_bother_the_runner_unless_asked_to_always(pool: PgPool) {
    let day = (Utc::now() - Span::days(2)).format("%m/%d/%Y").to_string();
    let text = format!("FRED MEYER\n{day} 05:42 PM\nTC# 5\nBANANAS 0.96 F\nEGGS 3.29 F\nSUBTOTAL 4.25\nTOTAL 4.25\n");
    let (url, log) = fake_runner(Mode::Answer(json!({ "lines": [] }))).await;
    let r = rig(&text, Jobs::new(&url, "test-token"), Policy::Auto);
    let v = scan(&r.app(pool.clone()), Uuid::new_v4()).await;
    assert_eq!((v["proposal"]["model"].clone(), v["proposal"]["checks"]["arithmetic"].clone()), (json!("skipped"), json!("ok")), "{v}");
    assert!(log.lock().unwrap().is_empty());
    let mut always = ScanCfg::off();
    always.dir = r.scan.dir.clone();
    always.tesseract = r.scan.tesseract.clone();
    always.jobs = Jobs::new(&url, "test-token");
    always.policy = Policy::Always;
    let app = router_full(pool, cfg(), KeyRing::default(), Arc::new(always));
    let v = scan(&app, Uuid::new_v4()).await;
    assert_eq!(v["proposal"]["model"], "used");
    assert!(!log.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// S2 review fixes (sprint/s2-fix-kb).
// ---------------------------------------------------------------------------

/// A pale picture with a few dark marks (so it is a picture, not a blank), `w` x `h`.
fn pale(w: u32, h: u32) -> Vec<u8> {
    let mut g = image::GrayImage::from_pixel(w, h, image::Luma([235]));
    for y in (0..h).step_by(97) {
        for x in 0..w.min(60) {
            g.put_pixel(x, y, image::Luma([30]));
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageLuma8(g).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

async fn state_of(pool: &PgPool, id: Uuid) -> String {
    sqlx::query_scalar("SELECT state FROM receipt_scans WHERE id = $1").bind(id).fetch_one(pool).await.unwrap()
}

/// MED 1: a 100 x 8000 picture is under the 40 MP input cap, but scaling it up to 1400 wide made 157 MP (a 100 x 400000
/// one made 7.8 GB and took the server down; `resume` then did it again at every boot). Now the picture is refused
/// with a sentence, before anything big is allocated, and a normal tall receipt still reads.
#[sqlx::test]
async fn an_extreme_aspect_picture_is_refused_before_it_is_scaled_up(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    assert!(kitchen_brain::ocr::preprocess(&pale(100, 8000)).is_err(), "the scaled-up size must be capped");
    assert!(kitchen_brain::ocr::preprocess_light(&pale(100, 8000)).is_err());
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    assert_eq!(v["state"], "ready", "a normal photo still reads: {v}");
    let tall = Uuid::new_v4();
    let (s, _) = put_photo(&app, tall, pale(100, 8000)).await;
    assert!(s == StatusCode::ACCEPTED || s == StatusCode::OK, "{s}");
    for _ in 0..100 {
        if state_of(&pool, tall).await == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (_, v) = call(&app, "GET", &format!("/api/v1/receipts/scans/{tall}"), None).await;
    assert_eq!(v["state"], "failed", "{v}");
    assert!(v["error"].as_str().is_some_and(|e| !e.is_empty()));
    // A long but real receipt (1:8) is fine.
    let (w, h) = kitchen_brain::ocr::preprocess(&pale(900, 7000)).map(|png| image::load_from_memory(&png).unwrap().to_luma8().dimensions()).unwrap();
    assert!(u64::from(w) * u64::from(h) <= 30_000_000, "{w}x{h}");
}

/// MED 1b: a scan whose reading crashed the process MAX_TRIES times is not started again at boot: it fails, stays in
/// the list (reviewable) and can be discarded. One that crashed fewer times is retried as before.
#[sqlx::test]
async fn resume_gives_up_on_a_scan_that_keeps_crashing_the_reading(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let (once, crashing) = (Uuid::new_v4(), Uuid::new_v4());
    for id in [once, crashing] {
        scan(&app, id).await;
        sqlx::query("UPDATE receipt_scans SET state = 'reading', ocr_text = NULL, proposal = NULL WHERE id = $1").bind(id).execute(&pool).await.unwrap();
    }
    sqlx::query("UPDATE receipt_scans SET attempts = 1 WHERE id = $1").bind(once).execute(&pool).await.unwrap();
    sqlx::query("UPDATE receipt_scans SET attempts = 3 WHERE id = $1").bind(crashing).execute(&pool).await.unwrap();
    kitchen_brain::scan::resume(pool.clone(), r.scan.clone(), kitchen_brain::DEFAULT_TZ.into()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_, v) = call(&app, "GET", &format!("/api/v1/receipts/scans/{crashing}"), None).await;
    assert_eq!(v["state"], "failed", "{v}");
    assert!(v["error"].as_str().unwrap().contains("discard"), "{v}");
    let (_, l) = call(&app, "GET", "/api/v1/receipts/scans", None).await;
    assert!(l["scans"].as_array().unwrap().iter().any(|s| s["id"] == json!(crashing)), "still reviewable in the list");
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{crashing}/discard"), None).await.0, StatusCode::OK);
    assert_eq!(state_of(&pool, crashing).await, "discarded");
    for _ in 0..100 {
        if state_of(&pool, once).await == "ready" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(state_of(&pool, once).await, "ready", "a scan that crashed once is read again");
    let tries: i32 = sqlx::query_scalar("SELECT attempts FROM receipt_scans WHERE id = $1").bind(once).fetch_one(&pool).await.unwrap();
    assert_eq!(tries, 2, "every start is counted");
}

impl Rig {
    /// Make the fake tesseract wait until `open()` (so a test can act while a photo is being read). It leaves `tesseract.started`
    /// when it is running, i.e. the photo has been preprocessed and the reading is at the OCR step.
    fn gate(&self) {
        let bin = self.dir.join("tesseract");
        std::fs::write(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo tesseract 5.fake; exit 0; fi\ntouch \"$0.started\"\nwhile [ ! -e \"$0.go\" ]; do sleep 0.1; done\ncat \"$0.txt\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn open(&self) {
        std::fs::write(self.dir.join("tesseract.go"), "").unwrap();
    }
}

/// MED 6: a scan discarded while it is being read stays discarded: no OCR text, no proposal, not in the list.
#[sqlx::test]
async fn a_scan_discarded_while_it_is_read_stays_discarded(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    r.gate();
    let app = r.app(pool.clone());
    let id = Uuid::new_v4();
    let (s, _) = put_photo(&app, id, png()).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    for _ in 0..600 {
        if r.dir.join("tesseract.started").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(r.dir.join("tesseract.started").exists(), "the reading never reached the OCR step");
    assert_eq!(state_of(&pool, id).await, "reading");
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/discard"), None).await.0, StatusCode::OK);
    r.open();
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let (st, text, prop): (String, Option<String>, Option<Value>) =
        sqlx::query_as("SELECT state, ocr_text, proposal FROM receipt_scans WHERE id = $1").bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!((st.as_str(), text, prop), ("discarded", None, None));
    assert_eq!(call(&app, "GET", &format!("/api/v1/receipts/scans/{id}"), None).await.0, StatusCode::NOT_FOUND);
    let (_, l) = call(&app, "GET", "/api/v1/receipts/scans", None).await;
    assert!(!l["scans"].as_array().unwrap().iter().any(|s| s["id"] == json!(id)));
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(json!({ "lines": [] }))).await.0, StatusCode::CONFLICT);
    assert_eq!(r.photos(), 0);
}

type Snapshot = (Vec<(String, String, bool)>, i64, i64, i64, i64);

/// Everything an undo has to restore: each item's state and whether it has a purchase, the events, the list lines.
async fn snapshot(pool: &PgPool) -> Snapshot {
    let items: Vec<(String, String, bool)> =
        sqlx::query_as("SELECT name_key, stock_state, last_bought_at IS NULL FROM items ORDER BY name_key").fetch_all(pool).await.unwrap();
    (
        items,
        count(pool, "item_events").await,
        sqlx::query_scalar("SELECT count(*) FROM item_events WHERE kind = 'BOUGHT'").fetch_one(pool).await.unwrap(),
        count(pool, "list_entries").await,
        sqlx::query_scalar("SELECT count(*) FROM list_entries WHERE checked").fetch_one(pool).await.unwrap(),
    )
}

/// MED 2: the photo logs the purchases, the Kroger JSON of the same trip is "covered" by them. Taking both back, in
/// either order, must leave no BOUGHT event, no ticked list line and the pre-receipt stock states.
#[sqlx::test]
async fn undoing_the_photo_and_the_kroger_json_of_one_trip_leaves_nothing_behind(pool: PgPool) {
    let r = rig(&fred(0), None, Policy::Off);
    let app = r.app(pool.clone());
    for undo_photo_first in [true, false] {
        for table in ["receipt_scans", "receipts", "item_events", "list_entries"] {
            sqlx::query(&format!("DELETE FROM {table}")).execute(&pool).await.unwrap();
        }
        sqlx::query("UPDATE items SET stock_state = 'UNKNOWN', last_bought_at = NULL").execute(&pool).await.unwrap();
        call(&app, "POST", "/api/v1/voice/add", Some(json!({ "item": "eggs" }))).await;
        sqlx::query("UPDATE item_events SET at = now() - interval '3 days'").execute(&pool).await.unwrap();
        let before = snapshot(&pool).await;
        ingest(&app, &r, Source::Photo, 0).await;
        ingest(&app, &r, Source::Json, 0).await;
        assert_eq!(state(&pool, "eggs").await, "STOCKED");
        let photo: Uuid = sqlx::query_scalar("SELECT id FROM receipts WHERE format = 'photo'").fetch_one(&pool).await.unwrap();
        let json_rcpt: Uuid = sqlx::query_scalar("SELECT id FROM receipts WHERE format = 'kroger_json'").fetch_one(&pool).await.unwrap();
        let order = if undo_photo_first { [photo, json_rcpt] } else { [json_rcpt, photo] };
        for (i, rid) in order.iter().enumerate() {
            let (s, u) = call(&app, "POST", &format!("/api/v1/receipts/{rid}/undo"), None).await;
            assert_eq!(s, StatusCode::OK, "{u}");
            if i == 0 {
                assert_eq!(state(&pool, "eggs").await, "STOCKED", "the other receipt still says it happened");
            }
        }
        assert_eq!(snapshot(&pool).await, before, "photo first: {undo_photo_first}");
        assert_eq!(bought(&pool, "eggs").await.len(), 0);
        assert_eq!(state(&pool, "eggs").await, "OUT");
    }
}

/// MED 3: taking a receipt back also takes back the aliases ITS "Remember this next time" created, and only those.
#[sqlx::test]
async fn undo_removes_the_aliases_the_receipt_created_and_only_those(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let towels = item(&pool, "paper towels").await;
    let banana = item(&pool, "banana").await;
    let aliases =
        || async { sqlx::query_as::<_, (String, Option<Uuid>)>("SELECT key, item_id FROM receipt_aliases ORDER BY key").fetch_all(&pool).await.unwrap() };
    // A hand-made alias: not any receipt's.
    sqlx::query("INSERT INTO receipt_aliases (kind, key, item_id, confirmed_by) VALUES ('name', 'fred_meyer:hand made', $1, 'Sam')")
        .bind(banana)
        .execute(&pool)
        .await
        .unwrap();
    // Receipt 1 remembers the oat milk and the paper towels.
    let id1 = Uuid::new_v4();
    let v = scan(&app, id1).await;
    let mut body = accept_certain(&v);
    for l in body["lines"].as_array_mut().unwrap() {
        if l["n"] == pline(&v, "OATLY OAT MILK")["n"] {
            *l = json!({ "n": l["n"], "action": "new", "itemName": "Oat milk", "remember": true });
        } else if l["n"] == pline(&v, "KRO PAPER TWL")["n"] {
            *l = json!({ "n": l["n"], "action": "item", "itemId": towels, "remember": true });
        }
    }
    let (s, c1) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id1}/confirm"), Some(body)).await;
    assert_eq!(s, StatusCode::OK, "{c1}");
    let after_one = aliases().await;
    assert!(after_one.len() >= 3, "{after_one:?}");
    // Receipt 2 (another day, another paper) remembers the paper towels again (already known) and the bananas (new).
    std::fs::write(r.dir.join("tesseract.txt"), fred(20).replace("TC# 4821 0093 1177 2650\n", "")).unwrap();
    let id2 = Uuid::new_v4();
    let v2 = scan(&app, id2).await;
    let mut body2 = accept_certain(&v2);
    for l in body2["lines"].as_array_mut().unwrap() {
        if l["n"] == pline(&v2, "KRO PAPER TWL")["n"] {
            *l = json!({ "n": l["n"], "action": "item", "itemId": towels, "remember": true });
        } else if l["n"] == pline(&v2, "BANANAS")["n"] {
            *l = json!({ "n": l["n"], "action": "item", "itemId": banana, "remember": true });
        }
    }
    let (s, c2) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id2}/confirm"), Some(body2)).await;
    assert_eq!(s, StatusCode::OK, "{c2}");
    let after_two = aliases().await;
    assert!(after_two.len() > after_one.len(), "the bananas were remembered: {after_two:?}");
    // Undo receipt 2: its banana alias goes; the paper-towel alias (receipt 1's) and the hand-made one stay.
    let (s, _) = call(&app, "POST", &format!("/api/v1/receipts/{}/undo", c2["receiptId"].as_str().unwrap()), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(aliases().await, after_one, "only what receipt 2 created went");
    // Undo receipt 1: everything it created goes, the hand-made alias stays.
    let (s, _) = call(&app, "POST", &format!("/api/v1/receipts/{}/undo", c1["receiptId"].as_str().unwrap()), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(aliases().await, vec![("fred_meyer:hand made".to_string(), Some(banana))]);
    // ...so a new scan of that paper asks again instead of settling the printed line by itself.
    std::fs::write(r.dir.join("tesseract.txt"), fred(1).replace("TC# 4821 0093 1177 2650\n", "")).unwrap();
    let again = scan(&app, Uuid::new_v4()).await;
    let line = pline(&again, "OATLY OAT MILK");
    assert_ne!(line["item"]["how"], "alias", "{line}");
    assert_ne!(line["certain"], true, "{line}");
}

/// LOW 7: the stored photo carries no EXIF / XMP / text metadata (a phone's GPS fix), and still decodes.
#[sqlx::test]
async fn stored_photos_carry_no_metadata(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    // A JPEG with an EXIF APP1 segment holding a (fake) GPS tag.
    let mut jpg = Vec::new();
    let g = image::GrayImage::from_pixel(300, 300, image::Luma([200]));
    image::DynamicImage::ImageLuma8(g).write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
    let payload = b"Exif\0\0GPSLatitudeSECRET-45.5231,-122.6765";
    let mut seg = vec![0xFF, 0xE1, 0, (payload.len() + 2) as u8];
    seg.extend_from_slice(payload);
    let mut with_exif = jpg[..2].to_vec();
    with_exif.extend(seg);
    with_exif.extend_from_slice(&jpg[2..]);
    assert!(with_exif.windows(6).any(|w| w == b"SECRET"));
    // A PNG with a tEXt chunk.
    let plain = png();
    let mut text = Vec::new();
    let chunk = b"tEXtCommentGPSSECRET-45.5,-122.6";
    text.extend_from_slice(&((chunk.len() - 4) as u32).to_be_bytes());
    text.extend_from_slice(chunk);
    text.extend_from_slice(&crc32(chunk).to_be_bytes());
    let mut with_text = plain[..33].to_vec(); // signature + IHDR (8 + 25)
    with_text.extend(text);
    with_text.extend_from_slice(&plain[33..]);
    assert!(with_text.windows(6).any(|w| w == b"SECRET"));
    for bytes in [with_exif, with_text] {
        let id = Uuid::new_v4();
        let (s, _) = put_photo(&app, id, bytes.clone()).await;
        assert!(s == StatusCode::ACCEPTED || s == StatusCode::OK, "{s}");
        let (path, n): (String, i32) =
            sqlx::query_as("SELECT image_path, image_bytes FROM receipt_scans WHERE id = $1").bind(id).fetch_one(&pool).await.unwrap();
        let stored = std::fs::read(&path).unwrap();
        assert!(!stored.windows(6).any(|w| w == b"SECRET"), "the metadata must not be stored");
        assert_eq!(stored.len() as i32, n);
        assert!(stored.len() < bytes.len());
        assert!(image::load_from_memory(&stored).is_ok(), "still a picture");
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Hold the receipts turn (one receipt at a time) so requests pile up behind it. Drop the transaction to let them go.
async fn hold_the_receipts_turn(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(7331001)").execute(&mut *tx).await.unwrap();
    tx
}

/// Wait until `n` connections to this database are waiting for a lock.
async fn wait_for_blocked(pool: &PgPool, n: i64) {
    for _ in 0..200 {
        let blocked: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'")
            .fetch_one(pool)
            .await
            .unwrap();
        if blocked >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{n} requests never waited for the lock");
}

/// Two phones (or a retry with an edited answer) confirm one photo at the same moment: one scan is one receipt.
/// The paper has no receipt number, so the edited price makes the second one look like a different receipt.
#[sqlx::test]
async fn one_scan_confirmed_twice_at_once_with_different_answers_is_one_receipt(pool: PgPool) {
    let r = rig(&fred(2).lines().filter(|l| !l.contains("TC#")).collect::<Vec<_>>().join("\n"), None, Policy::Off);
    let app = r.app(pool.clone());
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    assert!(v["proposal"]["receiptId"].is_null(), "{v}");
    let first = accept_certain(&v);
    let mut second = first.clone();
    second["lines"][0]["priceCents"] = json!(777);
    let path = format!("/api/v1/receipts/scans/{id}/confirm");
    let held = hold_the_receipts_turn(&pool).await;
    let send = |body: Value| {
        let (app, path) = (app.clone(), path.clone());
        tokio::spawn(async move { call(&app, "POST", &path, Some(body)).await })
    };
    let (a, b) = (send(first), send(second));
    wait_for_blocked(&pool, 2).await;
    drop(held);
    let (a, b) = (a.await.unwrap(), b.await.unwrap());
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK), "{} {}", a.1, b.1);
    assert_eq!(count(&pool, "receipts").await, 1, "one photo is one receipt");
    assert_eq!(a.1["receiptId"], b.1["receiptId"]);
    assert_eq!([&a.1, &b.1].iter().filter(|x| x["duplicate"] == true).count(), 1, "the later one is told it was already done");
}

/// One phone throws the photo away while the other confirms it: whichever is first wins, and the scan and the receipt agree.
#[sqlx::test]
async fn a_scan_discarded_while_it_is_being_confirmed_buys_nothing(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    let held = hold_the_receipts_turn(&pool).await;
    let confirm = {
        let (app, body) = (app.clone(), accept_certain(&v));
        tokio::spawn(async move { call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(body)).await })
    };
    wait_for_blocked(&pool, 1).await;
    assert_eq!(call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/discard"), None).await.0, StatusCode::OK);
    drop(held);
    assert_eq!(confirm.await.unwrap().0, StatusCode::CONFLICT);
    assert_eq!((count(&pool, "receipts").await, bought(&pool, "eggs").await.len()), (0, 0), "a discarded photo buys nothing");
}

/// The phone gives up waiting (20 s) while the confirm is in the queue: the scan and its receipt still change together.
#[sqlx::test]
async fn a_scan_is_marked_confirmed_in_the_same_transaction_as_its_receipt(pool: PgPool) {
    let r = rig(&fred(2), None, Policy::Off);
    let app = r.app(pool.clone());
    let id = Uuid::new_v4();
    let v = scan(&app, id).await;
    // Marking the scan fails: then there must be no receipt either.
    sqlx::query("ALTER TABLE receipt_scans ADD CONSTRAINT no_confirm CHECK (state <> 'confirmed')").execute(&pool).await.unwrap();
    let (s, _) = call(&app, "POST", &format!("/api/v1/receipts/scans/{id}/confirm"), Some(accept_certain(&v))).await;
    assert!(!s.is_success());
    assert_eq!((count(&pool, "receipts").await, bought(&pool, "eggs").await.len()), (0, 0));
}
