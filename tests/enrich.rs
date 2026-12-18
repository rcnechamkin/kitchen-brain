//! Enrichment (Open Food Facts, FoodData Central) against stand-in servers that serve
//! recorded, sanitized responses from tests/data/enrich. Nothing here touches the internet.
//! Each test gets its own database.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kitchen_brain::enrich::{self, Enricher};
use kitchen_brain::products::{self, Facts};
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const OATLY: &str = "00190646641016";
const BROTH: &str = "00051000121141";
const MILK: &str = "00011110415509";

#[derive(Default)]
struct Seen {
    off: Vec<String>,
    fdc: Vec<String>,
    agents: Vec<String>,
    keys: Vec<String>,
    /// Answer 429 to every call.
    busy: bool,
    /// Answer 500 to every call.
    down: bool,
}
type Shared = Arc<Mutex<Seen>>;

async fn off(State(s): State<Shared>, headers: HeaderMap, Path(file): Path<String>) -> Response {
    let code = file.trim_end_matches(".json").to_string();
    let mut s = s.lock().unwrap();
    s.off.push(code.clone());
    s.agents.push(headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
    if s.busy {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    if s.down {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let body = match code.as_str() {
        "0190646641016" => include_str!("data/enrich/off_oatmilk.json"),
        "0051000121141" => include_str!("data/enrich/off_broth.json"),
        _ => include_str!("data/enrich/off_not_found.json"),
    };
    ([("content-type", "application/json")], body).into_response()
}

async fn fdc(State(s): State<Shared>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut s = s.lock().unwrap();
    s.fdc.push(q.get("query").cloned().unwrap_or_default());
    s.keys.push(headers.get("x-api-key").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
    assert!(!q.contains_key("api_key"), "the key goes in a header, never a URL");
    ([("content-type", "application/json")], include_str!("data/enrich/fdc_broth.json")).into_response()
}

async fn sources() -> (String, Shared) {
    let shared: Shared = Arc::default();
    let app = Router::new().route("/api/v2/product/{file}", get(off)).route("/fdc/v1/foods/search", get(fdc)).with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), shared)
}

/// How many calls each source has had (one lock at a time: two guards in one expression deadlock).
fn counts(seen: &Shared) -> (usize, usize) {
    let s = seen.lock().unwrap();
    (s.off.len(), s.fdc.len())
}

fn enricher(base: &str, fdc_key: Option<&str>) -> Enricher {
    Enricher::new(base, base, fdc_key.map(str::to_string), Duration::ZERO)
}

fn config() -> Config {
    Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: None,
        kern_origin: None,
        kroger: None,
        tz: kitchen_brain::DEFAULT_TZ.into(),
    }
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A Kroger-described product the household has: registered, and linked to a catalog item.
async fn has(pool: &PgPool, gtin: &str, brand: &str, name: &str, size: &str, item: &str) {
    let f = Facts { gtin14: gtin.into(), brand: brand.into(), name: name.into(), size: size.into(), provenance: "kroger" };
    products::register(pool, &[f], &[]).await.unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM items WHERE name_key = $1").bind(item).fetch_one(pool).await.unwrap();
    sqlx::query("INSERT INTO item_products (item_id, gtin14, how) VALUES ($1, $2, 'kroger_pick') ON CONFLICT DO NOTHING")
        .bind(id)
        .bind(gtin)
        .execute(pool)
        .await
        .unwrap();
}

async fn row(pool: &PgPool, gtin: &str, source: &str) -> (String, Option<String>, String, i32) {
    sqlx::query_as("SELECT status, source_id, license, attempts FROM product_facts WHERE gtin14 = $1 AND source = $2")
        .bind(gtin)
        .bind(source)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn only_products_the_household_has_are_fetched_once_with_provenance(pool: PgPool) {
    let (base, seen) = sources().await;
    has(&pool, OATLY, "Oatly", "Oatly Dairy Free Original Oatmilk", "64 fl oz", "oat milk").await;
    has(&pool, MILK, "Fred Meyer", "Fred Meyer 2% Reduced Fat Milk Gallon", "1 gal", "milk").await;
    // A product Kroger showed in a search but nobody picked: not the household's, never fetched.
    products::register(
        &pool,
        &[Facts { gtin14: BROTH.into(), brand: "Swanson".into(), name: "Swanson Chicken Broth".into(), size: "32 oz".into(), provenance: "kroger" }],
        &[],
    )
    .await
    .unwrap();

    let e = enricher(&base, None);
    let run = enrich::run_once(&pool, &e, 10).await;
    assert_eq!((run.asked, run.found, run.missed, run.failed, run.busy), (2, 1, 1, 0, false));
    let mut asked = seen.lock().unwrap().off.clone();
    asked.sort();
    assert_eq!(asked, vec!["0011110415509", "0190646641016"], "barcodes as 13 digits, nothing else");
    assert!(seen.lock().unwrap().agents.iter().all(|a| a.starts_with("KitchenBrain/") && !a.contains('@')));
    assert!(seen.lock().unwrap().fdc.is_empty(), "no key: FoodData Central is off");

    let (status, source_id, license, attempts) = row(&pool, OATLY, "off").await;
    assert_eq!((status.as_str(), source_id.as_deref(), attempts), ("found", Some("0190646641016"), 0));
    assert!(license.starts_with("ODbL"));
    assert_eq!(row(&pool, MILK, "off").await.0, "not_found", "a miss is remembered");
    let nothing: i64 = sqlx::query_scalar("SELECT count(*) FROM product_facts WHERE gtin14 = $1").bind(BROTH).fetch_one(&pool).await.unwrap();
    assert_eq!(nothing, 0);

    // Nothing is due again: no calls.
    assert_eq!(enrich::run_once(&pool, &e, 10).await.asked, 0);
    assert_eq!(seen.lock().unwrap().off.len(), 2);

    // Past the TTL it is due again, and only that one.
    sqlx::query("UPDATE product_facts SET expires_at = now() - interval '1 minute' WHERE gtin14 = $1").bind(OATLY).execute(&pool).await.unwrap();
    assert_eq!(enrich::run_once(&pool, &e, 10).await.asked, 1);
    let days: f64 =
        sqlx::query_scalar("SELECT (extract(epoch FROM expires_at - fetched_at) / 86400)::float8 FROM product_facts WHERE gtin14 = $1 AND source = 'off'")
            .bind(OATLY)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!((days - 90.0).abs() < 0.01, "{days}");
    let days: f64 =
        sqlx::query_scalar("SELECT (extract(epoch FROM expires_at - fetched_at) / 86400)::float8 FROM product_facts WHERE gtin14 = $1 AND source = 'off'")
            .bind(MILK)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!((days - 14.0).abs() < 0.01, "{days}");
}

#[sqlx::test]
async fn the_limit_the_pause_and_a_slow_down_answer_are_respected(pool: PgPool) {
    let (base, seen) = sources().await;
    has(&pool, OATLY, "Oatly", "Oat", "64 fl oz", "oat milk").await;
    has(&pool, MILK, "Fred Meyer", "Milk", "1 gal", "milk").await;
    has(&pool, BROTH, "Swanson", "Broth", "32 oz", "chicken broth").await;
    let e = enricher(&base, None);
    assert_eq!(enrich::run_once(&pool, &e, 2).await.asked, 2, "at most the limit a run");
    assert_eq!(enrich::run_once(&pool, &e, 2).await.asked, 1, "then the rest");

    // A 429 stops the run at once and is retried later, not hammered.
    sqlx::query("UPDATE product_facts SET expires_at = now() - interval '1 minute'").execute(&pool).await.unwrap();
    seen.lock().unwrap().busy = true;
    seen.lock().unwrap().off.clear();
    let run = enrich::run_once(&pool, &e, 10).await;
    assert_eq!((run.asked, run.busy), (1, true));
    assert_eq!(seen.lock().unwrap().off.len(), 1);
}

#[sqlx::test]
async fn offline_changes_nothing_and_a_failure_never_erases_what_we_know(pool: PgPool) {
    let (base, seen) = sources().await;
    has(&pool, OATLY, "Oatly", "Oatly Dairy Free Original Oatmilk", "64 fl oz", "oat milk").await;
    let e = enricher(&base, None);
    enrich::run_once(&pool, &e, 10).await;
    assert_eq!(row(&pool, OATLY, "off").await.0, "found");

    // The source goes down once the facts are due again: the facts stay, the retry waits.
    sqlx::query("UPDATE product_facts SET expires_at = now() - interval '1 minute'").execute(&pool).await.unwrap();
    seen.lock().unwrap().down = true;
    let run = enrich::run_once(&pool, &e, 10).await;
    assert_eq!((run.asked, run.failed), (1, 1));
    let (status, _, _, attempts) = row(&pool, OATLY, "off").await;
    assert_eq!((status.as_str(), attempts), ("found", 1), "still the facts we had");
    let hours: f64 = sqlx::query_scalar("SELECT (extract(epoch FROM expires_at - now()) / 3600)::float8 FROM product_facts WHERE gtin14 = $1")
        .bind(OATLY)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!((0.9..1.1).contains(&hours), "retry in about an hour, not now: {hours}");
    assert_eq!(enrich::run_once(&pool, &e, 10).await.asked, 0);

    // No network at all (a closed port): an error row for a product with no facts, backing off.
    has(&pool, MILK, "Fred Meyer", "Fred Meyer 2% Milk", "1 gal", "milk").await;
    let dead = enricher("http://127.0.0.1:1", None);
    let run = enrich::run_once(&pool, &dead, 10).await;
    assert_eq!((run.asked, run.failed), (1, 1));
    assert_eq!(row(&pool, MILK, "off").await.0, "error");
    sqlx::query("UPDATE product_facts SET expires_at = now() - interval '1 minute' WHERE gtin14 = $1").bind(MILK).execute(&pool).await.unwrap();
    enrich::run_once(&pool, &dead, 10).await;
    let hours: f64 = sqlx::query_scalar("SELECT (extract(epoch FROM expires_at - now()) / 3600)::float8 FROM product_facts WHERE gtin14 = $1")
        .bind(MILK)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!((1.9..2.1).contains(&hours), "the second failure waits two hours: {hours}");
    assert_eq!(row(&pool, MILK, "off").await.3, 2);

    // The app is unaffected: the product reads fine with no facts for it.
    let app = router(pool.clone(), config());
    let (status, p) = call(&app, "GET", &format!("/api/v1/products/{MILK}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(p["enrichment"]["ingredients"]["unknown"], true);
    assert_eq!(p["name"], "Fred Meyer 2% Milk");
}

#[sqlx::test]
async fn food_data_central_needs_a_key_and_only_fills_what_open_food_facts_lacks(pool: PgPool) {
    let (base, seen) = sources().await;
    has(&pool, OATLY, "Oatly", "Oatly Dairy Free Original Oatmilk", "64 fl oz", "oat milk").await;
    has(&pool, MILK, "Fred Meyer", "Fred Meyer 2% Milk", "1 gal", "milk").await;
    // Open Food Facts has the oat milk with ingredients (FDC not asked) and not the milk (asked).
    // The mock FDC only knows the broth, so the milk's answer is "no entry".
    let e = enricher(&base, Some("test-key-not-real"));
    let run = enrich::run_once(&pool, &e, 10).await;
    assert_eq!(run.asked, 2, "both ask Open Food Facts first");
    let run = enrich::run_once(&pool, &e, 10).await;
    assert_eq!(run.asked, 1, "then FDC for the one Open Food Facts doesn't have");
    assert_eq!(seen.lock().unwrap().fdc, vec![MILK]);
    assert_eq!(seen.lock().unwrap().keys, vec!["test-key-not-real"]);
    assert_eq!(row(&pool, MILK, "fdc").await.0, "not_found", "a search hit with another GTIN is no answer");
    assert_eq!(enrich::run_once(&pool, &e, 10).await.asked, 0);

    // The broth: OFF has it with ingredients, so FDC is not asked unless OFF lacks them.
    has(&pool, BROTH, "Swanson", "Swanson Chicken Broth", "32 oz", "chicken broth").await;
    sqlx::query("INSERT INTO product_facts (gtin14, source, status, source_id, license, expires_at, facts) VALUES ($1, 'off', 'found', '0051000121141', 'x', now() + interval '30 days', '{\"name\":\"Chicken Broth\"}')")
        .bind(BROTH)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(enrich::run_once(&pool, &e, 10).await.asked, 1);
    let (status, source_id, license, _) = row(&pool, BROTH, "fdc").await;
    assert_eq!((status.as_str(), source_id.as_deref()), ("found", Some("2775968")));
    assert!(license.starts_with("CC0"));
}

#[sqlx::test]
async fn the_product_route_shows_every_fact_with_its_source_and_unknown_for_the_rest(pool: PgPool) {
    let (base, seen) = sources().await;
    // Kroger says 14.5 oz; Open Food Facts and FoodData Central both say 32 oz.
    has(&pool, BROTH, "Swanson", "Swanson Chicken Broth", "14.5 oz", "chicken broth").await;
    sqlx::query("INSERT INTO product_facts (gtin14, source, status, source_id, license, expires_at, facts) VALUES ($1, 'off', 'found', '0051000121141', 'ODbL', now() + interval '30 days', '{\"size\":\"32oz\",\"allergens\":[\"celery\"],\"nutritionPer100g\":{\"energyKcal\":10.0,\"sodiumMg\":358.0}}')")
        .bind(BROTH)
        .execute(&pool)
        .await
        .unwrap();
    let e = enricher(&base, Some("k"));
    enrich::run_once(&pool, &e, 10).await;
    let calls_before = counts(&seen);

    let app = router(pool.clone(), config());
    let (status, p) = call(&app, "GET", &format!("/api/v1/products/{BROTH}"), None).await;
    assert_eq!(status, StatusCode::OK, "{p}");
    let en = &p["enrichment"];
    // Ingredients: only FDC returned them, with its provenance.
    assert_eq!(en["ingredients"]["unknown"], false);
    assert!(en["ingredients"]["display"]["value"].as_str().unwrap().contains("CHICKEN STOCK"));
    assert_eq!((en["ingredients"]["display"]["source"].clone(), en["ingredients"]["display"]["sourceId"].clone()), (json!("fdc"), json!("2775968")));
    assert!(en["ingredients"]["display"]["license"].as_str().unwrap().starts_with("CC0"));
    assert!(en["ingredients"]["display"]["fetchedAt"].is_string());
    // Allergens: only OFF has them; FDC has none, so it is not listed as "none".
    assert_eq!(en["allergens"]["display"]["value"], json!(["celery"]));
    assert_eq!(en["allergens"]["values"].as_array().unwrap().len(), 1);
    // Fields nobody returned are unknown, not empty or zero.
    assert_eq!(en["mayContain"], json!({ "unknown": true, "display": null, "values": [] }));
    assert_eq!(en["imageUrl"]["unknown"], true);
    // Size: Kroger disagrees with the two that agree; every value stays, Kroger shown.
    assert_eq!(en["conflicts"], json!(["size", "nutritionPer100g"]));
    let size = &en["reconciled"]["size"];
    assert_eq!(size["conflict"], true);
    assert_eq!(size["display"]["source"], "kroger");
    let all: Vec<(String, String)> =
        size["candidates"].as_array().unwrap().iter().map(|c| (c["source"].as_str().unwrap().into(), c["value"].as_str().unwrap().into())).collect();
    assert_eq!(all, vec![("kroger".to_string(), "14.5 oz".to_string()), ("fdc".into(), "32.0 ONZ".into()), ("off".into(), "32oz".into())]);
    assert!(size["candidates"][0]["confidence"].as_f64().unwrap() > size["candidates"][2]["confidence"].as_f64().unwrap());
    // Nutrition: FDC's 4 kcal against OFF's 10 is a real disagreement in what the sources say.
    assert_eq!(en["nutritionPer100g"]["conflicts"], json!(["energyKcal"]));
    assert_eq!(en["nutritionPer100g"]["display"]["source"], "fdc");
    // Licenses: the attribution Open Food Facts' license asks for is part of the answer.
    assert!(en["attribution"].as_array().unwrap().iter().any(|a| a.as_str().unwrap().contains("Open Food Facts")));
    assert_eq!(en["sources"].as_array().unwrap().len(), 2);
    // Reading never fetches: no calls were made by the route.
    assert_eq!(counts(&seen), calls_before);
}

#[sqlx::test]
async fn the_picture_address_is_text_only_and_the_page_still_allows_only_its_own_images(pool: PgPool) {
    let (base, _seen) = sources().await;
    has(&pool, OATLY, "Oatly", "Oatly Dairy Free Original Oatmilk", "64 fl oz", "oat milk").await;
    enrich::run_once(&pool, &enricher(&base, None), 10).await;
    let app = router(pool.clone(), config());
    let (_, p) = call(&app, "GET", &format!("/api/v1/products/{OATLY}"), None).await;
    assert!(p["enrichment"]["imageUrl"]["display"]["value"].as_str().unwrap().starts_with("https://images.openfoodfacts.org/"));
    assert_eq!(p["enrichment"]["conflicts"], json!([]), "64 fl oz agrees with 64 fl oz");
    // Names differ in wording ("Oat-Milk"): shown on the name, but never counted as a conflict.
    assert_eq!(p["enrichment"]["reconciled"]["name"]["conflict"], true);
    assert_eq!(p["enrichment"]["reconciled"]["name"]["display"]["source"], "kroger");
    let res = app.clone().oneshot(Request::builder().uri("/healthz").body(Body::empty()).unwrap()).await.unwrap();
    let csp = res.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("img-src 'self'") && !csp.contains("openfoodfacts"), "{csp}");
}

#[sqlx::test]
async fn migrations_18_and_19_apply_and_guard_their_tables(pool: PgPool) {
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE version IN (18, 19) AND success").fetch_one(&pool).await.unwrap();
    assert_eq!(applied, 2);
    products::register(&pool, &[Facts { gtin14: OATLY.into(), brand: "".into(), name: "".into(), size: "".into(), provenance: "kroger" }], &[]).await.unwrap();
    for (source, status) in [("usda", "found"), ("off", "weird")] {
        let r = sqlx::query("INSERT INTO product_facts (gtin14, source, status, license, expires_at) VALUES ($1, $2, $3, 'x', now())")
            .bind(OATLY)
            .bind(source)
            .bind(status)
            .execute(&pool)
            .await;
        assert!(r.is_err(), "{source} {status}");
    }
    let r = sqlx::query("INSERT INTO product_facts (gtin14, source, status, license, expires_at) VALUES ('00000000000001', 'off', 'found', 'x', now())")
        .execute(&pool)
        .await;
    assert!(r.is_err(), "facts belong to a product");
    let r = sqlx::query("INSERT INTO diet_exclusions (term) VALUES ('Peanut')").execute(&pool).await;
    assert!(r.is_err(), "terms are stored lower case");
    let none: i64 = sqlx::query_scalar("SELECT count(*) FROM diet_exclusions").fetch_one(&pool).await.unwrap();
    let unverified: bool = sqlx::query_scalar("SELECT allow_unverified FROM diet_settings").fetch_one(&pool).await.unwrap();
    assert_eq!((none, unverified), (0, false), "default: no exclusions, unverified products held back");
}
