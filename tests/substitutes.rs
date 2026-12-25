//! Kroger substitutions and the household's dietary exclusions, through the router against a
//! stand-in Kroger. Each test gets its own database; nothing talks to the real Kroger.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use kitchen_brain::kroger::Settings;
use kitchen_brain::products;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const STORE: &str = "70100123";
// Real-shaped Kroger codes (a 0 and twelve digits), so each has a GTIN.
const SILK: &str = "0001111000001";
const OATLY: &str = "0001111000002";
const KROGER: &str = "0001111000003";
const SMALL: &str = "0001111000004";
const PACK: &str = "0001111000005";
const SOY: &str = "0001111000006";

type Shared = Arc<Mutex<Vec<String>>>;

fn catalog() -> Vec<Value> {
    let p = |id: &str, brand: &str, desc: &str, size: &str, price: f64| {
        json!({ "productId": id, "upc": id, "brand": brand, "description": desc,
                "items": [{ "size": size, "price": { "regular": price }, "inventory": { "stockLevel": "HIGH" } }],
                "aisleLocations": [{ "description": "Aisle 24", "number": "24" }] })
    };
    vec![
        p(SILK, "Silk", "Silk Oat Milk", "64 fl oz", 4.99),
        p(OATLY, "Oatly", "Oatly Oat Milk", "1.89 L", 5.99),
        p(KROGER, "Kroger", "Kroger Oat Milk", "64 fl oz", 3.49),
        p(SMALL, "Simple Truth", "Simple Truth Oat Milk", "32 fl oz", 2.99),
        p(PACK, "Kroger", "Kroger Oat Milk Shelf Stable", "12 ct", 20.0),
        p(SOY, "Silk", "Silk Oat Milk Soy Blend", "64 fl oz", 4.5),
    ]
}

async fn token() -> Response {
    Json(json!({ "access_token": "app-token", "expires_in": 1800 })).into_response()
}

async fn kroger_products(State(out): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Response {
    let out = out.lock().unwrap().clone();
    let mut all = catalog();
    for p in all.iter_mut().filter(|p| out.iter().any(|id| p["productId"] == id.as_str())) {
        p["items"][0]["inventory"]["stockLevel"] = json!("TEMPORARILY_OUT_OF_STOCK");
    }
    let data: Vec<Value> = if let Some(ids) = q.get("filter.productId") {
        let ids: Vec<&str> = ids.split(',').collect();
        all.into_iter().filter(|p| ids.contains(&p["productId"].as_str().unwrap())).collect()
    } else {
        // Every product is a hit for the item's words, in catalog order.
        all
    };
    Json(json!({ "data": data })).into_response()
}

async fn one_location() -> Response {
    Json(json!({ "data": { "locationId": STORE, "chain": "FRED MEYER", "name": "Fred Meyer", "address": {} } })).into_response()
}

async fn kroger() -> (String, Shared) {
    let out: Shared = Arc::default();
    let app = Router::new()
        .route("/v1/connect/oauth2/token", post(token))
        .route("/v1/products", get(kroger_products))
        .route("/v1/locations/{id}", get(one_location))
        .with_state(out.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), out)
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

async fn oat_milk(pool: &PgPool) -> String {
    sqlx::query_scalar::<_, uuid::Uuid>("SELECT id FROM items WHERE name_key = 'oat milk'").fetch_one(pool).await.unwrap().to_string()
}

/// Store picked, "oat milk" searched (so every product is known), and `pick` chosen for the item.
async fn setup(pool: &PgPool, app: &Router, pick: Option<&str>) -> String {
    let (status, _) = call(app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": STORE }))).await;
    assert_eq!(status, StatusCode::OK);
    call(app, "GET", "/api/v1/kroger/search?q=oat%20milk", None).await;
    let item = oat_milk(pool).await;
    if let Some(id) = pick {
        let (status, _) = call(app, "PUT", &format!("/api/v1/kroger/choices/{item}"), Some(json!({ "productId": id }))).await;
        assert_eq!(status, StatusCode::OK);
    }
    item
}

/// Kroger's product went out of stock since the cache was filled (a day passes).
async fn tomorrow(pool: &PgPool) {
    sqlx::query("UPDATE kroger_products SET fetched_at = now() - interval '2 days'").execute(pool).await.unwrap();
    sqlx::query("UPDATE kroger_searches SET fetched_at = now() - interval '2 days'").execute(pool).await.unwrap();
}

fn ids(v: &Value, key: &str) -> Vec<String> {
    v[key].as_array().unwrap().iter().map(|s| s["product"]["productId"].as_str().or_else(|| s["productId"].as_str()).unwrap().to_string()).collect()
}

async fn facts(pool: &PgPool, upc: &str, allergens: &[&str], ingredients: &str) {
    let g = products::kroger_upc13(upc).unwrap();
    let f = json!({ "allergens": allergens, "ingredients": ingredients });
    sqlx::query("INSERT INTO product_facts (gtin14, source, status, source_id, license, expires_at, facts) VALUES ($1, 'off', 'found', 'x', 'ODbL', now() + interval '30 days', $2::jsonb)")
        .bind(g)
        .bind(f.to_string())
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test]
async fn when_the_pick_is_out_substitutes_rank_by_size_then_brand_then_price(pool: PgPool) {
    let (base, out) = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    let item = setup(&pool, &app, Some(SILK)).await;

    // In stock: nothing is needed, but the list is there.
    let (status, s) = call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!((s["needed"].clone(), s["anyBrand"].clone(), s["original"]["productId"].clone()), (json!(false), json!(false), json!(SILK)));

    *out.lock().unwrap() = vec![SILK.into(), SMALL.into()];
    tomorrow(&pool).await;
    let (_, s) = call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await;
    assert_eq!(s["needed"], true);
    // Same size: Silk's other (the brand), then Kroger $3.49, then Oatly 1.89 L ($5.99, the same
    // package in litres). The 32 fl oz one is out of stock, the 12-pack is not a carton of milk.
    assert_eq!(ids(&s, "suggestions"), vec![SOY, KROGER, OATLY]);
    assert_eq!(s["suggestions"][0]["size"], "same");
    assert!(s["suggestions"][0]["reasons"].as_array().unwrap().contains(&json!("same brand")));
    assert_eq!(s["suggestions"][2]["size"], "same", "1.89 L is 64 fl oz");
    let left: Vec<(String, String)> =
        s["leftOut"].as_array().unwrap().iter().map(|l| (l["productId"].as_str().unwrap().into(), l["why"].as_str().unwrap().into())).collect();
    assert!(left.contains(&(SMALL.to_string(), "out of stock".to_string())), "{left:?}");
    assert!(left.iter().any(|(id, why)| id == PACK && why.starts_with("package size")), "{left:?}");

    // Asking twice is the same answer.
    let (_, again) = call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}?limit=2"), None).await;
    assert_eq!(ids(&again, "suggestions"), vec![SOY, KROGER]);
    assert_eq!(call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await.1["suggestions"], s["suggestions"]);
}

#[sqlx::test]
async fn any_brand_has_no_brand_preference_and_needs_no_substitute(pool: PgPool) {
    let (base, _out) = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    let item = setup(&pool, &app, None).await;
    let (_, s) = call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await;
    assert_eq!((s["needed"].clone(), s["anyBrand"].clone(), s["original"].clone()), (json!(false), json!(true), Value::Null));
    // The top result (Silk, 64 fl oz) sets the size; then price decides, brand doesn't.
    assert_eq!(ids(&s, "suggestions"), vec![KROGER, SOY, SILK, OATLY, SMALL]);
}

#[sqlx::test]
async fn brands_the_household_picked_before_come_before_strangers(pool: PgPool) {
    let (base, out) = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    let item = setup(&pool, &app, Some(OATLY)).await;
    // The household once picked Kroger's for this item too (the pick trigger links it).
    call(&app, "PUT", &format!("/api/v1/kroger/choices/{item}"), Some(json!({ "productId": KROGER }))).await;
    call(&app, "PUT", &format!("/api/v1/kroger/choices/{item}"), Some(json!({ "productId": OATLY }))).await;
    *out.lock().unwrap() = vec![OATLY.into()];
    tomorrow(&pool).await;
    let (_, s) = call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await;
    assert_eq!(s["needed"], true);
    // Not Oatly's own brand, so: the brand picked before (Kroger), then the rest by price.
    assert_eq!(ids(&s, "suggestions")[..3], [KROGER.to_string(), SOY.to_string(), SILK.to_string()]);
    assert!(s["suggestions"][0]["reasons"].as_array().unwrap().contains(&json!("a brand you've had before")));
}

#[sqlx::test]
async fn products_with_excluded_allergens_are_never_suggested(pool: PgPool) {
    let (base, out) = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    let item = setup(&pool, &app, Some(SILK)).await;
    *out.lock().unwrap() = vec![SILK.into()];
    tomorrow(&pool).await;
    let path = format!("/api/v1/kroger/substitutes/{item}");

    // Default: no exclusions, nothing held back.
    let (_, none) = call(&app, "GET", "/api/v1/household/diet", None).await;
    assert_eq!(none, json!({ "exclude": [], "allowUnverified": false }));
    let (_, s) = call(&app, "GET", &path, None).await;
    assert_eq!(ids(&s, "suggestions"), vec![SOY, KROGER, OATLY, SMALL]);

    // Soy is excluded. Nothing is known about what's inside any of them, except that one's name
    // says soy: the household's default holds the unknown ones back too.
    let (status, d) = call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["  Soy "] }))).await;
    assert_eq!((status, d), (StatusCode::OK, json!({ "exclude": ["soy"], "allowUnverified": false })));
    let (_, s) = call(&app, "GET", &path, None).await;
    assert_eq!(ids(&s, "suggestions"), Vec::<String>::new());
    let why = |s: &Value, id: &str| s["leftOut"].as_array().unwrap().iter().find(|l| l["productId"] == id).unwrap()["why"].as_str().unwrap().to_string();
    assert_eq!(why(&s, SOY), "soy: soy is in its name");
    assert_eq!(why(&s, KROGER), "nothing is known about its ingredients");

    // Facts arrive: Kroger's is checked clear, Oatly's lists soy among its allergens.
    facts(&pool, KROGER, &[], "Oat base (water, oats), sea salt").await;
    facts(&pool, OATLY, &["soybeans", "gluten"], "Oat base, soy lecithin").await;
    let (_, s) = call(&app, "GET", &path, None).await;
    assert_eq!(ids(&s, "suggestions"), vec![KROGER]);
    assert_eq!(s["suggestions"][0]["allergens"], "clear");
    assert_eq!(why(&s, OATLY), "soy: its allergens list soybeans");

    // Allowing the unchecked: they come after the checked, and say so. The soy ones stay out.
    call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["soy"], "allowUnverified": true }))).await;
    let (_, s) = call(&app, "GET", &path, None).await;
    assert_eq!(ids(&s, "suggestions"), vec![KROGER, SMALL]);
    assert_eq!(s["suggestions"][1]["allergens"], "unverified");
    assert_eq!(s["diet"], json!({ "exclude": ["soy"], "allowUnverified": true }));

    // Clearing the list puts back the default.
    call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": [] }))).await;
    let (_, s) = call(&app, "GET", &path, None).await;
    assert_eq!(ids(&s, "suggestions"), vec![SOY, KROGER, OATLY, SMALL]);
}

#[sqlx::test]
async fn the_diet_setting_is_validated_and_replaced_as_a_whole(pool: PgPool) {
    let app = router(pool.clone(), config(None));
    for bad in [
        json!({ "exclude": ["a"] }),
        json!({ "exclude": ["x".repeat(41)] }),
        json!({ "exclude": ["bell\u{7}x"] }),
        json!({ "exclude": (0..31).map(|i| format!("thing {i}")).collect::<Vec<_>>() }),
    ] {
        assert_eq!(call(&app, "PUT", "/api/v1/household/diet", Some(bad)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (_, d) = call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["Peanut", "peanut", "Tree Nuts"], "allowUnverified": true }))).await;
    assert_eq!(d, json!({ "exclude": ["peanut", "tree nuts"], "allowUnverified": true }), "lower case, no repeats, sorted");
    // Leaving allowUnverified out leaves it as it was.
    let (_, d) = call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["dairy"] }))).await;
    assert_eq!(d, json!({ "exclude": ["dairy"], "allowUnverified": true }));
    assert_eq!(call(&app, "GET", "/api/v1/household/diet", None).await.1, d);
}

#[sqlx::test]
async fn substitutes_need_kroger_a_store_and_a_known_item(pool: PgPool) {
    let off = router(pool.clone(), config(None));
    let item = oat_milk(&pool).await;
    assert_eq!(call(&off, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await.0, StatusCode::NOT_FOUND);
    let (base, _out) = kroger().await;
    let app = router(pool.clone(), config(Some(&base)));
    assert_eq!(call(&app, "GET", &format!("/api/v1/kroger/substitutes/{item}"), None).await.0, StatusCode::UNPROCESSABLE_ENTITY, "no store picked yet");
    assert_eq!(call(&app, "GET", "/api/v1/kroger/substitutes/00000000-0000-0000-0000-000000000000", None).await.0, StatusCode::NOT_FOUND);
}
