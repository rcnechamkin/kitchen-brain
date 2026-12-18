//! Product identity: the migration, the backfill from the Kroger cache (and that running
//! it again changes nothing), the hook that registers every product Kroger returns, the
//! pick trigger and the read-only routes. Each test gets its own database; a stand-in
//! Kroger answers on a local port.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::Query;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use kitchen_brain::kroger::Settings;
use kitchen_brain::products::{self, Changed, Facts, NoGtin, Seen, Source};
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const STORE: &str = "70100123";

/// Real codes from the Kroger cache (and a produce PLU).
fn catalog() -> Vec<Value> {
    let product = |id: &str, brand: &str, desc: &str, size: &str| {
        json!({ "productId": id, "upc": id, "brand": brand, "description": desc,
                "items": [{ "size": size, "price": { "regular": 3.49 }, "inventory": { "stockLevel": "HIGH" } }],
                "aisleLocations": [{ "description": "Aisle 24", "number": "24" }] })
    };
    vec![
        product("0001111041550", "Fred Meyer", "Fred Meyer 2% Reduced Fat Milk Gallon", "1 gal"),
        product("0019064664101", "Oatly", "Oatly Dairy Free Original Oatmilk", "64 fl oz"),
        product("0000000004011", "", "Banana", "1 lb"),
    ]
}

async fn token() -> Response {
    Json(json!({ "access_token": "app-token", "expires_in": 1800 })).into_response()
}

async fn kroger_products(Query(q): Query<HashMap<String, String>>) -> Response {
    let all = catalog();
    let data: Vec<Value> = if let Some(ids) = q.get("filter.productId") {
        let ids: Vec<&str> = ids.split(',').collect();
        all.into_iter().filter(|p| ids.contains(&p["productId"].as_str().unwrap())).collect()
    } else {
        let term = q.get("filter.term").cloned().unwrap_or_default();
        all.into_iter().filter(|p| p["description"].as_str().unwrap().to_lowercase().contains(&term)).collect()
    };
    Json(json!({ "data": data })).into_response()
}

async fn one_location() -> Response {
    Json(json!({ "data": { "locationId": STORE, "chain": "FRED MEYER", "name": "Fred Meyer", "address": {} } })).into_response()
}

async fn kroger() -> String {
    let app =
        Router::new().route("/v1/connect/oauth2/token", post(token)).route("/v1/products", get(kroger_products)).route("/v1/locations/{id}", get(one_location));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn config(api_base: Option<&str>) -> Config {
    Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: None,
        kern_origin: None,
        tz: kitchen_brain::DEFAULT_TZ.into(),
        kroger: api_base.map(|base| Settings {
            client_id: "id".into(),
            client_secret: "secret".into(),
            api_base: base.into(),
            redirect_uri: "http://localhost:8600/kroger/callback".into(),
        }),
    }
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    let res = app.clone().oneshot(req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn an_item(pool: &PgPool, name: &str) -> uuid::Uuid {
    sqlx::query_scalar("SELECT id FROM items WHERE name_key = $1").bind(name).fetch_one(pool).await.unwrap()
}

/// Every row of the three tables, timestamps included, to compare before and after.
async fn snapshot(pool: &PgPool) -> String {
    let q = "SELECT coalesce(json_agg(t ORDER BY t::text), '[]')::text FROM ";
    let mut out = String::new();
    for table in ["products", "product_ids", "item_products"] {
        let rows: String = sqlx::query_scalar(&format!("{q}{table} t")).fetch_one(pool).await.unwrap();
        out.push_str(&rows);
    }
    out
}

async fn cache(pool: &PgPool, p: &Value, at: &str) {
    let product = kitchen_brain::kroger::product_from(p).unwrap();
    sqlx::query("INSERT INTO kroger_products (location_id, product_id, data, fetched_at) VALUES ($1, $2, $3::jsonb, $4::timestamptz)")
        .bind(STORE)
        .bind(&product.product_id)
        .bind(serde_json::to_string(&product).unwrap())
        .bind(at)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test]
async fn the_migration_makes_the_tables_and_guards_the_keys(pool: PgPool) {
    let applied: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM _sqlx_migrations WHERE version = 15 AND success)").fetch_one(&pool).await.unwrap();
    assert!(applied);
    for bad in ["0011110415509", "0001111041550X", ""] {
        let r = sqlx::query("INSERT INTO products (gtin14, provenance) VALUES ($1, 'kroger')").bind(bad).execute(&pool).await;
        assert!(r.is_err(), "{bad:?} isn't 14 digits");
    }
    let r = sqlx::query("INSERT INTO product_ids (source, raw_id) VALUES ('kroger', '1')").execute(&pool).await;
    assert!(r.is_err(), "unknown source");
    let r = sqlx::query("INSERT INTO product_ids (source, raw_id, gtin14) VALUES ('costco_item', '1', '00011110415509')").execute(&pool).await;
    assert!(r.is_err(), "a GTIN must be a product first");
}

#[sqlx::test]
async fn backfill_reads_the_kroger_cache_and_picks_and_running_it_again_changes_nothing(pool: PgPool) {
    let all = catalog();
    for (p, at) in all.iter().zip(["2026-12-16T01:00:00Z", "2026-12-16T02:00:00Z", "2026-12-16T03:00:00Z"]) {
        cache(&pool, p, at).await;
    }
    // The same product at a second store, fetched later: one product, seen at the later time.
    sqlx::query("INSERT INTO kroger_products (location_id, product_id, data, fetched_at) SELECT '70100456', product_id, data, '2026-12-16T05:00:00Z' FROM kroger_products WHERE product_id = '0001111041550'")
        .execute(&pool)
        .await
        .unwrap();
    // A pick saved before products existed (no trigger link then: nothing registered yet).
    let milk = an_item(&pool, "milk").await;
    sqlx::query("INSERT INTO kroger_choices (item_id, product_id) VALUES ($1, '0001111041550')").bind(milk).execute(&pool).await.unwrap();
    let linked: i64 = sqlx::query_scalar("SELECT count(*) FROM item_products").fetch_one(&pool).await.unwrap();
    assert_eq!(linked, 0);

    let first = products::backfill(&pool).await.unwrap();
    assert_eq!(first, Changed { products: 2, ids: 6, links: 1 }, "two real products (the PLU isn't one), 3 x upc + productId, the pick");
    assert_eq!(products::totals(&pool).await.unwrap(), (2, 6, 4, 1));

    let row: (String, String, String, String) =
        sqlx::query_as("SELECT brand, name, size, provenance FROM products WHERE gtin14 = '00011110415509'").fetch_one(&pool).await.unwrap();
    assert_eq!(row, ("Fred Meyer".into(), "Fred Meyer 2% Reduced Fat Milk Gallon".into(), "1 gal".into(), "kroger".into()));
    let seen: DateTime<Utc> =
        sqlx::query_scalar("SELECT seen_at FROM product_ids WHERE source = 'kroger_upc13' AND raw_id = '0001111041550'").fetch_one(&pool).await.unwrap();
    assert_eq!(seen.to_rfc3339(), "2026-12-16T05:00:00+00:00");
    let plu: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT gtin14, no_gtin FROM product_ids WHERE source = 'kroger_upc13' AND raw_id = '0000000004011'").fetch_one(&pool).await.unwrap();
    assert_eq!(plu, (None, Some("restricted".into())), "the raw PLU is kept, with why it has no GTIN");
    let oatly: Option<String> =
        sqlx::query_scalar("SELECT gtin14 FROM product_ids WHERE source = 'kroger_product_id' AND raw_id = '0019064664101'").fetch_one(&pool).await.unwrap();
    assert_eq!(oatly.as_deref(), Some("00190646641016"));

    let before = snapshot(&pool).await;
    assert_eq!(products::backfill(&pool).await.unwrap(), Changed::default(), "a second run writes nothing");
    assert_eq!(snapshot(&pool).await, before, "and every row, timestamps too, is as it was");
}

#[sqlx::test]
async fn a_known_gtin_is_never_replaced_and_seen_times_only_widen(pool: PgPool) {
    let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
    let facts = [Facts { gtin14: "00036000291452".into(), brand: "B".into(), name: "N".into(), size: "1".into(), provenance: "kroger" }];
    // A Costco item a person matched to a product (the normalizer alone never gives it one).
    products::register(&pool, &facts, &[]).await.unwrap();
    sqlx::query("INSERT INTO product_ids (source, raw_id, gtin14, first_seen_at, seen_at) VALUES ('costco_item', '1234567', '00036000291452', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z')")
        .execute(&pool)
        .await
        .unwrap();
    let costco = |t: &str| Seen { source: Source::CostcoItem, raw_id: "1234567".into(), norm: products::costco_item("1234567"), at: at(t) };
    assert_eq!(costco("2026-12-12T00:00:00Z").norm, Err(NoGtin::Unconfirmed));
    products::register(&pool, &[], &[costco("2026-12-12T00:00:00Z"), costco("2026-12-01T00:00:00Z")]).await.unwrap();
    products::register(&pool, &[], &[costco("2026-12-01T00:00:00Z")]).await.unwrap();
    let row: (Option<String>, Option<String>, DateTime<Utc>, DateTime<Utc>) =
        sqlx::query_as("SELECT gtin14, no_gtin, first_seen_at, seen_at FROM product_ids WHERE raw_id = '1234567'").fetch_one(&pool).await.unwrap();
    assert_eq!(row, (Some("00036000291452".into()), None, at("2026-12-01T00:00:00Z"), at("2026-12-12T00:00:00Z")));

    // Another source's facts don't overwrite Kroger's; Kroger's own newer ones do.
    let off = [Facts { provenance: "off", name: "Other".into(), ..facts[0].clone() }];
    assert_eq!(products::register(&pool, &off, &[]).await.unwrap().products, 0);
    let newer = [Facts { name: "N2".into(), ..facts[0].clone() }];
    assert_eq!(products::register(&pool, &newer, &[]).await.unwrap().products, 1);
    assert_eq!(products::register(&pool, &newer, &[]).await.unwrap().products, 0);
    // An id with a GTIN but no facts yet still gets a (bare) product to point at.
    let o = Seen { source: Source::Off, raw_id: "4006381333931".into(), norm: products::off("4006381333931"), at: at("2026-12-12T00:00:00Z") };
    assert_eq!(products::register(&pool, &[], &[o]).await.unwrap(), Changed { products: 1, ids: 1, links: 0 });
    let prov: String = sqlx::query_scalar("SELECT provenance FROM products WHERE gtin14 = '04006381333931'").fetch_one(&pool).await.unwrap();
    assert_eq!(prov, "off");
}

#[sqlx::test]
async fn every_product_kroger_returns_is_registered_and_a_pick_links_its_item(pool: PgPool) {
    let base = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    assert_eq!(call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": STORE }))).await.0, StatusCode::OK);

    // The Kroger search answers as it always has...
    let (status, found) = call(&app, "GET", "/api/v1/kroger/search?q=reduced%20fat%20milk", None).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let ids: Vec<&str> = found["products"].as_array().unwrap().iter().map(|p| p["productId"].as_str().unwrap()).collect();
    assert_eq!(ids, ["0001111041550"]);
    // ...and what it returned is now a product, by GTIN, with its raw ids.
    let (status, p) = call(&app, "GET", "/api/v1/products/011110415509", None).await;
    assert_eq!(status, StatusCode::OK, "{p}");
    assert_eq!((p["gtin14"].as_str(), p["brand"].as_str(), p["size"].as_str()), (Some("00011110415509"), Some("Fred Meyer"), Some("1 gal")));
    let raw: Vec<(&str, &str)> = p["ids"].as_array().unwrap().iter().map(|i| (i["source"].as_str().unwrap(), i["rawId"].as_str().unwrap())).collect();
    assert_eq!(raw, [("kroger_product_id", "0001111041550"), ("kroger_upc13", "0001111041550")]);
    assert_eq!(p["items"], json!([]));

    // Picking it links the item (the trigger), and the item lists its products.
    let milk = an_item(&pool, "milk").await;
    let (status, _) = call(&app, "PUT", &format!("/api/v1/kroger/choices/{milk}"), Some(json!({ "productId": "0001111041550" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = call(&app, "GET", &format!("/api/v1/items/{milk}/products"), None).await;
    assert_eq!(listed["item"]["name"], "Milk");
    assert_eq!(listed["products"][0]["gtin14"], "00011110415509");
    assert_eq!(listed["products"][0]["how"], "kroger_pick");
    let (_, p) = call(&app, "GET", "/api/v1/products/0001111041550?source=kroger_upc13", None).await;
    assert_eq!(p["items"][0]["name"], "Milk", "found by its raw Kroger id too");

    // An "any brand" pick names no product, so it links nothing; the earlier link stays.
    let (status, _) = call(&app, "PUT", &format!("/api/v1/kroger/choices/{milk}"), Some(json!({ "anyBrand": "oatmilk" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(products::totals(&pool).await.unwrap(), (2, 4, 4, 1), "the any-brand search registered Oatly");
    // Picking the other product adds a second link: an item means many products.
    call(&app, "PUT", &format!("/api/v1/kroger/choices/{milk}"), Some(json!({ "productId": "0019064664101" }))).await;
    let (_, listed) = call(&app, "GET", &format!("/api/v1/items/{milk}/products"), None).await;
    assert_eq!(listed["products"].as_array().unwrap().len(), 2);

    // Seeing them again adds nothing new.
    let before: (i64, i64, i64, i64) = products::totals(&pool).await.unwrap();
    sqlx::query("UPDATE kroger_searches SET fetched_at = now() - interval '2 days'").execute(&pool).await.unwrap();
    assert_eq!(call(&app, "GET", "/api/v1/kroger/search?q=reduced%20fat%20milk", None).await.0, StatusCode::OK);
    assert_eq!(products::totals(&pool).await.unwrap(), before);

    // A produce search: the PLU is kept raw, and is no product.
    assert_eq!(call(&app, "GET", "/api/v1/kroger/search?q=banana", None).await.0, StatusCode::OK);
    let (status, _) = call(&app, "GET", "/api/v1/products/0000000004011?source=kroger_upc13", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn registering_never_gets_in_krogers_way(pool: PgPool) {
    let base = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    assert_eq!(call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": STORE }))).await.0, StatusCode::OK);
    // Break registration outright: Kroger still answers and still caches.
    sqlx::query("ALTER TABLE product_ids RENAME TO product_ids_gone").execute(&pool).await.unwrap();
    let (status, found) = call(&app, "GET", "/api/v1/kroger/search?q=oatmilk", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found["products"][0]["productId"], "0019064664101");
    let cached: i64 = sqlx::query_scalar("SELECT count(*) FROM kroger_products").fetch_one(&pool).await.unwrap();
    assert_eq!(cached, 1);
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM products").fetch_one(&pool).await.unwrap();
    assert_eq!(kept, 0, "the failed registration left nothing half-done");
}

#[sqlx::test]
async fn the_product_routes_check_what_they_are_given(pool: PgPool) {
    let app = router(pool.clone(), config(None));
    assert_eq!(call(&app, "GET", "/api/v1/products/011110415508", None).await.0, StatusCode::UNPROCESSABLE_ENTITY, "bad check digit");
    assert_eq!(call(&app, "GET", "/api/v1/products/abc", None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(call(&app, "GET", "/api/v1/products/011110415509", None).await.0, StatusCode::NOT_FOUND, "valid, not seen yet");
    assert_eq!(call(&app, "GET", "/api/v1/products/0000000004011?source=nope", None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let missing = uuid::Uuid::new_v4();
    assert_eq!(call(&app, "GET", &format!("/api/v1/items/{missing}/products"), None).await.0, StatusCode::NOT_FOUND);
    let milk = an_item(&pool, "milk").await;
    let (status, listed) = call(&app, "GET", &format!("/api/v1/items/{milk}/products"), None).await;
    assert_eq!((status, listed["products"].clone()), (StatusCode::OK, json!([])));
    // With the household key on, they need it like every /api/ route.
    let keyed = router(pool, Config { api_key: Some("k".into()), ..config(None) });
    assert_eq!(call(&keyed, "GET", &format!("/api/v1/items/{milk}/products"), None).await.0, StatusCode::UNAUTHORIZED);
}

// ---------------------------------------------------------------------------
// Costco and Target: no official API Kitchen Brain may use, nothing scraped. A person says
// which product an id is, and notes a price off a shelf or a receipt.
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn a_person_confirms_which_product_a_costco_or_target_id_is(pool: PgPool) {
    let app = router(pool.clone(), config(None));
    let milk = "00011110415509";
    products::register(
        &pool,
        &[Facts { gtin14: milk.into(), brand: "Fred Meyer".into(), name: "Milk".into(), size: "1 gal".into(), provenance: "kroger" }],
        &[],
    )
    .await
    .unwrap();
    let path = format!("/api/v1/products/{milk}/ids");

    let (status, ok) = call(&app, "PUT", &path, Some(json!({ "source": "costco_item", "rawId": " 1234567 " }))).await;
    assert_eq!(
        (status, ok["confirmed"].clone(), ok["productCreated"].clone(), ok["rawId"].clone()),
        (StatusCode::OK, json!(true), json!(false), json!("1234567")),
        "{ok}"
    );
    let (status, found) = call(&app, "GET", "/api/v1/products/1234567?source=costco_item", None).await;
    assert_eq!((status, found["gtin14"].clone()), (StatusCode::OK, json!(milk)));
    assert!(found["ids"].as_array().unwrap().iter().any(|i| i["source"] == "costco_item" && i["rawId"] == "1234567"));
    // Target's two ids.
    for (source, raw) in [("target_tcin", "12345678"), ("target_dpci", "123-45-6789")] {
        assert_eq!(call(&app, "PUT", &path, Some(json!({ "source": source, "rawId": raw }))).await.0, StatusCode::OK, "{source}");
    }

    // Again: nothing changes. Snapshot with timestamps proves it for the row.
    let before = snapshot(&pool).await;
    let (status, _) = call(&app, "PUT", &path, Some(json!({ "source": "costco_item", "rawId": "1234567" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot(&pool).await, before);

    // The same id for a different product is refused and the first match stays.
    let other = "00190646641016";
    let (status, _) = call(&app, "PUT", &format!("/api/v1/products/{other}/ids"), Some(json!({ "source": "costco_item", "rawId": "1234567" }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let still: Option<String> =
        sqlx::query_scalar("SELECT gtin14 FROM product_ids WHERE source = 'costco_item' AND raw_id = '1234567'").fetch_one(&pool).await.unwrap();
    assert_eq!(still.as_deref(), Some(milk));
    let none: i64 = sqlx::query_scalar("SELECT count(*) FROM products WHERE gtin14 = $1").bind(other).fetch_one(&pool).await.unwrap();
    assert_eq!(none, 0, "a refused match leaves no product behind");

    // A product nobody has seen yet is created bare, with who said so.
    let (_, made) = call(&app, "PUT", &format!("/api/v1/products/{other}/ids"), Some(json!({ "source": "costco_item", "rawId": "7654321" }))).await;
    assert_eq!(made["productCreated"], true);
    let prov: String = sqlx::query_scalar("SELECT provenance FROM products WHERE gtin14 = $1").bind(other).fetch_one(&pool).await.unwrap();
    assert_eq!(prov, "costco_item");

    // What can't be confirmed: Kroger's ids, unknown sources, malformed ids, store-only codes.
    for body in [
        json!({ "source": "kroger_upc13", "rawId": "0001111041550" }),
        json!({ "source": "nope", "rawId": "1" }),
        json!({ "source": "costco_item", "rawId": "12ab" }),
        json!({ "source": "costco_item", "rawId": "" }),
        json!({ "source": "target_dpci", "rawId": "12-345-6789" }),
    ] {
        assert_eq!(call(&app, "PUT", &path, Some(body)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(
        call(&app, "PUT", "/api/v1/products/12345/ids", Some(json!({ "source": "costco_item", "rawId": "1" }))).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test]
async fn prices_noted_by_hand_are_integer_cents_newest_per_store(pool: PgPool) {
    let app = router(pool.clone(), config(None));
    let milk = "00011110415509";
    products::register(&pool, &[Facts { gtin14: milk.into(), brand: "".into(), name: "Milk".into(), size: "1 gal".into(), provenance: "kroger" }], &[])
        .await
        .unwrap();
    let path = format!("/api/v1/products/{milk}/prices");

    let (status, first) = call(&app, "POST", &path, Some(json!({ "store": "Costco", "cents": 549, "package": "2 gal" }))).await;
    assert_eq!((status, first["noted"].clone()), (StatusCode::OK, json!(true)), "{first}");
    // A retried tap is the same note.
    let (_, again) = call(&app, "POST", &path, Some(json!({ "store": "costco", "cents": 549, "package": "2 gal" }))).await;
    assert_eq!(again["noted"], false);
    // A new price at the same store replaces it as the current one; the old one stays as history.
    call(&app, "POST", &path, Some(json!({ "store": "Costco", "cents": 579, "package": "2 gal" }))).await;
    call(&app, "POST", &path, Some(json!({ "store": "Target", "cents": 389 }))).await;
    let (_, p) = call(&app, "GET", &format!("/api/v1/products/{milk}"), None).await;
    let shown: Vec<(String, i64, String)> = p["prices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["store"].as_str().unwrap().into(), x["cents"].as_i64().unwrap(), x["source"].as_str().unwrap().into()))
        .collect();
    assert_eq!(shown, vec![("Costco".to_string(), 579, "manual".to_string()), ("Target".into(), 389, "manual".into())]);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM product_prices").fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 3);

    for bad in [
        json!({ "store": "Costco", "cents": 0 }),
        json!({ "store": "Costco", "cents": -5 }),
        json!({ "store": "Costco", "cents": 10_000_001 }),
        json!({ "store": "  ", "cents": 100 }),
        json!({ "store": "Costco", "cents": 100, "package": "x".repeat(41) }),
    ] {
        assert_eq!(call(&app, "POST", &path, Some(bad)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
    // A price in dollars (a fraction) is not cents.
    assert!(call(&app, "POST", &path, Some(json!({ "store": "Costco", "cents": 5.49 }))).await.0.is_client_error());
    assert_eq!(call(&app, "POST", "/api/v1/products/00190646641016/prices", Some(json!({ "store": "Costco", "cents": 100 }))).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn the_same_price_noted_by_two_taps_at_once_is_one_note(pool: PgPool) {
    let app = router(pool.clone(), config(None));
    let milk = "00011110415509";
    products::register(&pool, &[Facts { gtin14: milk.into(), brand: "".into(), name: "Milk".into(), size: "1 gal".into(), provenance: "kroger" }], &[])
        .await
        .unwrap();
    let path = format!("/api/v1/products/{milk}/prices");
    let body = || Some(json!({ "store": "Costco", "cents": 549, "package": "2 gal" }));
    let (a, b, c, d) = tokio::join!(
        call(&app, "POST", &path, body()),
        call(&app, "POST", &path, body()),
        call(&app, "POST", &path, body()),
        call(&app, "POST", &path, body())
    );
    let answers = [a, b, c, d];
    assert!(answers.iter().all(|(s, _)| *s == StatusCode::OK));
    assert_eq!(answers.iter().filter(|(_, v)| v["noted"] == json!(true)).count(), 1, "exactly one tap is the note");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM product_prices").fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 1);
}

#[sqlx::test]
async fn a_price_note_waits_for_a_simultaneous_identical_one_and_does_not_double_it(pool: PgPool) {
    // Deterministic version of the race: another transaction holds the (product, store) lock and has written the
    // note but not yet committed. Without the lock the route can't see that row and writes a second one.
    let app = router(pool.clone(), config(None));
    let milk = "00011110415509";
    products::register(&pool, &[Facts { gtin14: milk.into(), brand: "".into(), name: "Milk".into(), size: "1 gal".into(), provenance: "kroger" }], &[])
        .await
        .unwrap();
    let mut other = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text || '|' || lower($2::text), 0))")
        .bind(milk)
        .bind("Costco")
        .execute(&mut *other)
        .await
        .unwrap();
    sqlx::query("INSERT INTO product_prices (gtin14, store, cents, package, noted_by) VALUES ($1, 'Costco', 549, '2 gal', 'Sam')")
        .bind(milk)
        .execute(&mut *other)
        .await
        .unwrap();
    let path = format!("/api/v1/products/{milk}/prices");
    let tap = tokio::spawn(async move { call(&app, "POST", &path, Some(json!({ "store": "costco", "cents": 549, "package": "2 gal" }))).await });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    other.commit().await.unwrap();
    let (status, answer) = tap.await.unwrap();
    assert_eq!((status, answer["noted"].clone()), (StatusCode::OK, json!(false)), "{answer}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM product_prices").fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 1);
}
