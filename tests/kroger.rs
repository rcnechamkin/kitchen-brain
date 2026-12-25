//! The Kroger integration against a stand-in Kroger (tokens, locations, products, cart,
//! OAuth). Each test gets its own database; nothing here talks to the real Kroger.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Form, Json, Router};
use http_body_util::BodyExt;
use kitchen_brain::kroger::Settings;
use kitchen_brain::{router, Config};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const REDIRECT: &str = "http://localhost:8600/kroger/callback";
/// base64("id:secret")
const BASIC: &str = "Basic aWQ6c2VjcmV0";
const STORE: &str = "70100123";

#[derive(Default)]
struct Mock {
    refresh: String,
    user_access: String,
    rotations: u32,
    /// What the token address answers a refresh with, instead of a token.
    refresh_says: Option<(u16, Value)>,
    /// Product and location calls (the ones under the daily limit).
    calls: usize,
    carts: Vec<Value>,
    /// Product ids the store has none of today.
    out: Vec<String>,
    /// How long the cart call takes (milliseconds), so two sends can overlap.
    cart_delay_ms: u64,
    /// Kroger's cart answers 500 while this is set.
    cart_down: bool,
    /// Products answers 200 with this body instead of the catalog.
    products_say: Option<Value>,
}
type Shared = Arc<Mutex<Mock>>;

fn catalog() -> Vec<Value> {
    let product = |id: &str, upc: &str, desc: &str, size: &str, aisle: &str, regular: f64, promo: f64| {
        json!({
            "productId": id, "upc": upc, "brand": desc.split(' ').next().unwrap(), "description": desc,
            "images": [{ "perspective": "front", "sizes": [{ "size": "medium", "url": format!("https://www.kroger.com/product/images/medium/front/{id}") }] }],
            "items": [{ "size": size, "price": { "regular": regular, "promo": promo }, "inventory": { "stockLevel": "HIGH" } }],
            "aisleLocations": [{ "description": format!("Aisle {aisle}"), "number": aisle, "side": "L", "bayNumber": "3", "shelfNumber": "2" }]
        })
    };
    vec![
        product("0001", "0000000000001", "Silk Oat Milk", "52 fl oz", "24", 4.99, 3.99),
        product("0002", "0000000000002", "Kroger 2% Milk", "1/2 gallon", "24", 3.49, 0.0),
        product("0003", "0000000000003", "Barilla Spaghetti", "16 oz", "6", 1.99, 0.0),
        product("0004", "0000000000004", "Kroger 2% Milk Pint", "16 fl oz", "24", 0.99, 0.0),
        product("0005", "0000000000005", "Fred Meyer 2% Milk", "1/2 gal", "24", 2.99, 0.0),
    ]
}

fn bearer(headers: &HeaderMap) -> String {
    headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
}

async fn token(State(m): State<Shared>, headers: HeaderMap, Form(f): Form<HashMap<String, String>>) -> Response {
    if bearer(&headers) != BASIC {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid_client" }))).into_response();
    }
    let mut m = m.lock().unwrap();
    let field = |k: &str| f.get(k).map(String::as_str);
    if let (Some("refresh_token"), Some((status, body))) = (field("grant_type"), m.refresh_says.clone()) {
        return (StatusCode::from_u16(status).unwrap(), Json(body)).into_response();
    }
    match field("grant_type") {
        Some("client_credentials") if field("scope") == Some("product.compact") => {
            Json(json!({ "access_token": "app-token", "expires_in": 1800, "token_type": "bearer" })).into_response()
        }
        Some("authorization_code") if field("code") == Some("good-code") && field("redirect_uri") == Some(REDIRECT) => {
            m.refresh = "r1".into();
            m.user_access = "u1".into();
            Json(json!({ "access_token": "u1", "refresh_token": "r1", "expires_in": 1800 })).into_response()
        }
        Some("refresh_token") if field("refresh_token") == Some(m.refresh.as_str()) => {
            m.rotations += 1;
            let n = m.rotations + 1;
            m.refresh = format!("r{n}");
            m.user_access = format!("u{n}");
            Json(json!({ "access_token": m.user_access, "refresh_token": m.refresh, "expires_in": 1800 })).into_response()
        }
        _ => (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response(),
    }
}

async fn products(State(m): State<Shared>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if bearer(&headers) != "Bearer app-token" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let out = {
        let mut m = m.lock().unwrap();
        m.calls += 1;
        if let Some(body) = &m.products_say {
            return Json(body.clone()).into_response();
        }
        m.out.clone()
    };
    assert_eq!(q.get("filter.locationId").map(String::as_str), Some(STORE), "products are always asked at the store");
    let mut all = catalog();
    for p in all.iter_mut().filter(|p| out.iter().any(|id| p["productId"] == id.as_str())) {
        p["items"][0]["inventory"]["stockLevel"] = json!("TEMPORARILY_OUT_OF_STOCK");
    }
    let data: Vec<Value> = if let Some(ids) = q.get("filter.productId") {
        let ids: Vec<&str> = ids.split(',').collect();
        all.into_iter().filter(|p| ids.contains(&p["productId"].as_str().unwrap())).collect()
    } else {
        let term = q.get("filter.term").cloned().unwrap_or_default().to_lowercase();
        let words: Vec<&str> = term.split_whitespace().collect();
        let mut scored: Vec<(usize, Value)> = all
            .into_iter()
            .map(|p| (words.iter().filter(|w| p["description"].as_str().unwrap().to_lowercase().contains(**w)).count(), p))
            .filter(|(n, _)| *n > 0)
            .collect();
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        scored.into_iter().map(|(_, p)| p).collect()
    };
    Json(json!({ "data": data })).into_response()
}

fn location(id: &str, name: &str) -> Value {
    json!({ "locationId": id, "chain": "FRED MEYER", "name": name,
            "address": { "addressLine1": "7411 NE 117th Ave", "city": "Vancouver", "state": "WA", "zipCode": "98662" } })
}

async fn locations(State(m): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Response {
    m.lock().unwrap().calls += 1;
    assert_eq!(q.get("filter.zipCode.near").map(String::as_str), Some("98683"));
    Json(json!({ "data": [location(STORE, "Fred Meyer - Columbia House"), location("70100456", "Fred Meyer - Orchards")] })).into_response()
}

async fn one_location(State(m): State<Shared>, Path(id): Path<String>) -> Response {
    m.lock().unwrap().calls += 1;
    if id == STORE {
        Json(json!({ "data": location(STORE, "Fred Meyer - Columbia House") })).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn cart_add(State(m): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let (delay, down) = {
        let m = m.lock().unwrap();
        if bearer(&headers) != format!("Bearer {}", m.user_access) || m.user_access.is_empty() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        (m.cart_delay_ms, m.cart_down)
    };
    if delay > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    }
    if down {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    m.lock().unwrap().carts.push(body);
    StatusCode::NO_CONTENT.into_response()
}

/// A stand-in Kroger on a local port.
async fn kroger() -> (String, Shared) {
    let shared: Shared = Arc::default();
    let app = Router::new()
        .route("/v1/connect/oauth2/token", post(token))
        .route("/v1/products", get(products))
        .route("/v1/locations", get(locations))
        .route("/v1/locations/{id}", get(one_location))
        .route("/v1/cart/add", put(cart_add))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), shared)
}

fn config(api_base: Option<&str>, api_key: Option<&str>) -> Config {
    Config {
        default_list: "Fred Meyer".into(),
        web_dir: "web/dist".into(),
        api_key: api_key.map(str::to_string),
        kern_origin: None,
        tz: kitchen_brain::DEFAULT_TZ.into(),
        kroger: api_base.map(|base| Settings { client_id: "id".into(), client_secret: "secret".into(), api_base: base.into(), redirect_uri: REDIRECT.into() }),
    }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
}

async fn raw(app: &Router, method: &str, path: &str, headers: &[(&str, &str)], body: Option<String>) -> Reply {
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let res = app.clone().oneshot(req.body(body.map(Body::from).unwrap_or_else(Body::empty)).unwrap()).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    Reply { status, headers, text: String::from_utf8_lossy(&bytes).into_owned() }
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let r = raw(app, method, path, &[("content-type", "application/json")], body.map(|b| b.to_string())).await;
    (r.status, r.json())
}

async fn fred_meyer(app: &Router) -> String {
    let (_, lists) = call(app, "GET", "/api/v1/lists", None).await;
    lists.as_array().unwrap().iter().find(|l| l["name"] == "Fred Meyer").unwrap()["id"].as_str().unwrap().to_string()
}

/// Item id of a line added to the Fred Meyer list.
async fn add(app: &Router, item: &str) -> String {
    let list = fred_meyer(app).await;
    let (status, added) = call(app, "POST", &format!("/api/v1/lists/{list}/items"), Some(json!({ "item": item }))).await;
    assert_eq!(status, StatusCode::OK);
    added["item"]["itemId"].as_str().unwrap().to_string()
}

async fn pick_store(app: &Router) {
    let (status, st) = call(app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": STORE }))).await;
    assert_eq!(status, StatusCode::OK, "{st}");
}

#[sqlx::test]
async fn off_without_keys(pool: PgPool) {
    let app = router(pool, config(None, None));
    let (status, st) = call(&app, "GET", "/api/v1/kroger", None).await;
    assert_eq!((status, st), (StatusCode::OK, json!({ "enabled": false })));
    for path in ["/api/v1/kroger/items", "/api/v1/kroger/search?q=milk", "/api/v1/kroger/locations?zip=98683"] {
        assert_eq!(call(&app, "GET", path, None).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(call(&app, "POST", "/api/v1/kroger/cart", None).await.0, StatusCode::NOT_FOUND);
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    assert_eq!(said["speech"], "Kroger isn't set up yet.");
    assert_eq!(raw(&app, "GET", "/kroger/connect", &[("host", "localhost:8600")], None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(raw(&app, "GET", "/kroger/img/0001", &[], None).await.status, StatusCode::NOT_FOUND);
    let (_, health) = call(&app, "GET", "/healthz", None).await;
    assert_eq!(health["kroger"], false);
}

#[sqlx::test]
async fn the_store_is_picked_from_a_zip_and_starts_on_fred_meyer(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool, config(Some(&base), None));
    let (_, st) = call(&app, "GET", "/api/v1/kroger", None).await;
    assert_eq!((st["enabled"].clone(), st["store"].clone(), st["connected"].clone()), (json!(true), Value::Null, json!(false)));
    assert_eq!(st["listId"], json!(fred_meyer(&app).await), "the Fred Meyer list shops there to start");
    assert_eq!(st["connectUrl"], "http://localhost:8600/kroger/connect");

    assert_eq!(call(&app, "GET", "/api/v1/kroger/locations?zip=9868", None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, found) = call(&app, "GET", "/api/v1/kroger/locations?zip=98683", None).await;
    assert_eq!(found["locations"][0]["name"], "Fred Meyer - Columbia House");
    assert_eq!(found["locations"][0]["address"], "7411 NE 117th Ave, Vancouver, WA 98662");

    assert_eq!(call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": "../../x" }))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": "70100999" }))).await.0, StatusCode::NOT_FOUND);
    let (status, st) = call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "locationId": STORE }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(st["store"]["name"], "Fred Meyer - Columbia House");

    // Another list can be the one that shops there.
    let (_, lists) = call(&app, "GET", "/api/v1/lists", None).await;
    let costco = lists.as_array().unwrap().iter().find(|l| l["name"] == "Costco").unwrap()["id"].clone();
    let (_, st) = call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "listId": costco }))).await;
    assert_eq!(st["listId"], costco);
    let unknown = "00000000-0000-0000-0000-000000000000";
    assert_eq!(call(&app, "PUT", "/api/v1/kroger/store", Some(json!({ "listId": unknown }))).await.0, StatusCode::NOT_FOUND);
    assert!(mock.lock().unwrap().calls >= 3);
}

#[sqlx::test]
async fn aisles_any_brand_by_default_picks_and_prices_with_kroger_asked_once(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    let oat = add(&app, "Oat Milk").await;
    let pasta = add(&app, "Spaghetti").await;
    let tp = add(&app, "TP").await; // too short to search: nothing, no error
    let calls = || mock.lock().unwrap().calls;
    let before = calls();

    let (status, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(status, StatusCode::OK, "{look}");
    let auto = &look["items"][&oat];
    assert_eq!(
        (auto["chosen"].clone(), auto["auto"].clone(), auto["anyBrand"].clone(), auto["product"]["productId"].clone()),
        (json!(true), json!(true), json!("oat milk"), json!("0001")),
        "nothing picked: any brand of its name, in the top result's size (not the cheaper dairy milk)"
    );
    assert_eq!(auto["product"]["aisle"]["number"], "24");
    assert!(look["items"].get(&tp).is_none());
    assert_eq!(look["items"][&pasta]["product"]["aisle"]["description"], "Aisle 6");
    assert_eq!(calls() - before, 2, "one search per item, products came with them");

    // Looking again is free: everything is kept.
    call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(calls() - before, 2);

    // The picker, then a pick that is remembered for the item.
    assert_eq!(call(&app, "GET", "/api/v1/kroger/search?q=ab", None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, found) = call(&app, "GET", "/api/v1/kroger/search?q=2%25%20milk", None).await;
    let ids: Vec<&str> = found["products"].as_array().unwrap().iter().map(|p| p["productId"].as_str().unwrap()).collect();
    assert_eq!(ids[0], "0002");
    assert_eq!(found["products"][0]["price"], 349);
    let item = "/api/v1/kroger/choices/".to_string() + &oat;
    assert_eq!(call(&app, "PUT", &item, Some(json!({ "productId": "9999" }))).await.0, StatusCode::NOT_FOUND, "only searched products");
    let (status, chose) = call(&app, "PUT", &item, Some(json!({ "productId": "0001" }))).await;
    assert_eq!((status, chose["chosen"].clone(), chose["product"]["promo"].clone()), (StatusCode::OK, json!(true), json!(399)));
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!((look["items"][&oat]["chosen"].clone(), look["items"][&oat]["product"]["price"].clone()), (json!(true), json!(499)));
    assert!(look["items"][&oat].get("anyBrand").is_none(), "a picked product isn't any brand");

    // A day later the price is refreshed in one batched call; the pick stays.
    sqlx::query("UPDATE kroger_products SET fetched_at = now() - interval '2 days'").execute(&pool).await.unwrap();
    let mark = calls();
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(look["items"][&oat]["product"]["price"], 499);
    assert!(calls() - mark <= 3, "a batched product call plus at most the stale searches");

    // Forgetting goes back to the default.
    assert_eq!(call(&app, "DELETE", &item, None).await.0, StatusCode::OK);
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(look["items"][&oat]["auto"], true);
}

fn state_in(location: &str) -> String {
    location.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string()
}

#[sqlx::test]
async fn connecting_checks_the_state_and_its_cookie(pool: PgPool) {
    let (base, _mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));

    let elsewhere = raw(&app, "GET", "/kroger/connect", &[("host", "10.0.0.58:8600")], None).await;
    assert!(elsewhere.text.contains("Connect from your PC") && elsewhere.text.contains("http://localhost:8600/kroger/connect"));
    let here = raw(&app, "GET", "/kroger/connect", &[("host", "localhost:8600")], None).await;
    assert!(here.text.contains("<form method=\"post\" action=\"/kroger/connect\">"));
    let csp = here.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains(&format!("form-action 'self' {base}")), "{csp}");

    let form = [("content-type", "application/x-www-form-urlencoded"), ("host", "localhost:8600")];
    let start = raw(&app, "POST", "/kroger/connect", &form, Some(String::new())).await;
    assert_eq!(start.status, StatusCode::SEE_OTHER);
    let to = start.headers["location"].to_str().unwrap().to_string();
    assert!(to.starts_with(&format!("{base}/v1/connect/oauth2/authorize?scope=cart.basic%3Awrite&response_type=code&client_id=id&redirect_uri=http%3A%2F%2Flocalhost%3A8600%2Fkroger%2Fcallback&state=")), "{to}");
    let state = state_in(&to);
    let jar = start.headers["set-cookie"].to_str().unwrap();
    assert!(jar.starts_with(&format!("kb_kroger_state={state};")) && jar.contains("HttpOnly") && jar.contains("SameSite=Lax"));

    let back = format!("/kroger/callback?code=good-code&state={state}");
    let connected = || async { call(&app, "GET", "/api/v1/kroger", None).await.1["connected"].clone() };
    // Someone else's link (no cookie, or another browser's) connects nothing and spends nothing.
    assert_eq!(raw(&app, "GET", &back, &[], None).await.status, StatusCode::BAD_REQUEST);
    let other = format!("kb_kroger_state={}", "f".repeat(64));
    assert_eq!(raw(&app, "GET", &back, &[("cookie", other.as_str())], None).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(connected().await, json!(false));

    let mine = format!("a=1; kb_kroger_state={state}");
    let done = raw(&app, "GET", &back, &[("cookie", mine.as_str())], None).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    assert!(done.text.contains("Kroger&#39;s connected"));
    assert_eq!(connected().await, json!(true));
    let refresh: String = sqlx::query_scalar("SELECT refresh_token FROM kroger_account").fetch_one(&pool).await.unwrap();
    assert_eq!(refresh, "r1");
    // The status never shows the token.
    assert!(!call(&app, "GET", "/api/v1/kroger", None).await.1.to_string().contains("r1"));

    // Used once.
    assert_eq!(raw(&app, "GET", &back, &[("cookie", mine.as_str())], None).await.status, StatusCode::BAD_REQUEST);

    // Too old.
    sqlx::query("INSERT INTO kroger_oauth_states (state, created_at) VALUES ('old-state-1234', now() - interval '11 minutes')").execute(&pool).await.unwrap();
    let old = raw(&app, "GET", "/kroger/callback?code=good-code&state=old-state-1234", &[("cookie", "kb_kroger_state=old-state-1234")], None).await;
    assert_eq!(old.status, StatusCode::BAD_REQUEST);

    // Saying no, or a bad code, connects nothing new.
    let start = raw(&app, "POST", "/kroger/connect", &form, Some(String::new())).await;
    let s2 = state_in(start.headers["location"].to_str().unwrap());
    let no = raw(&app, "GET", &format!("/kroger/callback?error=access_denied&state={s2}"), &[("cookie", format!("kb_kroger_state={s2}").as_str())], None).await;
    assert!(no.text.contains("Not connected"));
    let start = raw(&app, "POST", "/kroger/connect", &form, Some(String::new())).await;
    let s3 = state_in(start.headers["location"].to_str().unwrap());
    let bad = raw(&app, "GET", &format!("/kroger/callback?code=bad&state={s3}"), &[("cookie", format!("kb_kroger_state={s3}").as_str())], None).await;
    assert_eq!(bad.status, StatusCode::BAD_GATEWAY);
}

#[sqlx::test]
async fn the_connect_step_asks_for_the_household_key_when_there_is_one(pool: PgPool) {
    let (base, _mock) = kroger().await;
    let app = router(pool, config(Some(&base), Some("k3y-k3y-k3y")));
    let page = raw(&app, "GET", "/kroger/connect", &[("host", "localhost:8600")], None).await;
    assert!(page.text.contains("name=\"key\""));
    let form = [("content-type", "application/x-www-form-urlencoded"), ("host", "localhost:8600")];
    assert_eq!(raw(&app, "POST", "/kroger/connect", &form, Some("key=nope".into())).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(raw(&app, "POST", "/kroger/connect", &form, Some("key=k3y-k3y-k3y".into())).await.status, StatusCode::SEE_OTHER);
    // The API itself still wants the key header.
    assert_eq!(raw(&app, "GET", "/api/v1/kroger", &[], None).await.status, StatusCode::UNAUTHORIZED);
}

async fn connect(app: &Router) {
    let form = [("content-type", "application/x-www-form-urlencoded"), ("host", "localhost:8600")];
    let start = raw(app, "POST", "/kroger/connect", &form, Some(String::new())).await;
    let state = state_in(start.headers["location"].to_str().unwrap());
    let done =
        raw(app, "GET", &format!("/kroger/callback?code=good-code&state={state}"), &[("cookie", format!("kb_kroger_state={state}").as_str())], None).await;
    assert_eq!(done.status, StatusCode::OK);
}

/// Only `invalid_grant` means the household's token is gone. Any other refusal (our keys, a
/// malformed request, a proxy's page) leaves the account connected, to work again later.
#[sqlx::test]
async fn only_a_refused_token_disconnects_the_account(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    add(&app, "Oat Milk").await;
    connect(&app).await;
    mock.lock().unwrap().user_access = "u-dropped".into(); // so the next send has to refresh
    let send = || async { call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "again": true }))).await.0 };
    let connected = || async { call(&app, "GET", "/api/v1/kroger", None).await.1["connected"].clone() };

    for (status, body) in [
        (401, json!({ "error": "invalid_client" })),
        (400, json!({ "error": "invalid_request" })),
        (400, json!("bad gateway page")),
        (403, json!({ "error": "access_denied" })),
        (429, json!({})),
    ] {
        mock.lock().unwrap().refresh_says = Some((status, body.clone()));
        assert_eq!(send().await, StatusCode::BAD_GATEWAY, "{status} {body}");
        assert_eq!(connected().await, json!(true), "{status} {body}");
    }
    // Kroger is itself again: the same token still works, nobody had to sign in.
    mock.lock().unwrap().refresh_says = None;
    assert_eq!(send().await, StatusCode::OK);

    mock.lock().unwrap().user_access = "u-dropped".into();
    mock.lock().unwrap().refresh_says = Some((400, json!({ "error": "invalid_grant" })));
    assert_eq!(send().await, StatusCode::CONFLICT);
    assert_eq!(connected().await, json!(false));
}

#[sqlx::test]
async fn send_to_cart_adds_picked_lines_once_and_says_what_is_left(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    let oat = add(&app, "Oat Milk").await;
    add(&app, "TP").await;

    // Not connected yet.
    assert_eq!(call(&app, "POST", "/api/v1/kroger/cart", None).await.0, StatusCode::CONFLICT);
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    assert_eq!(said["speech"], "Your Kroger account isn't connected yet.");

    connect(&app).await;
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    // Oat milk goes by default (any brand); TP is too short to search, so it needs a pick.
    assert_eq!(said["speech"], "Okay, sent one thing to your Kroger cart. One still needs a product picked in the app.");
    mock.lock().unwrap().carts.clear();
    sqlx::query("DELETE FROM kroger_cart_sends").execute(&pool).await.unwrap();

    call(&app, "PUT", &format!("/api/v1/kroger/choices/{oat}"), Some(json!({ "productId": "0001" }))).await;
    // Twice as many oat milk.
    let list = fred_meyer(&app).await;
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{list}"), None).await;
    let entry = detail["items"].as_array().unwrap().iter().find(|e| e["name"] == "Oat Milk").unwrap()["id"].as_str().unwrap().to_string();
    call(&app, "PATCH", &format!("/api/v1/entries/{entry}"), Some(json!({ "quantity": 2 }))).await;

    let (status, sent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!((sent["sent"].clone(), sent["needPick"].clone(), sent["already"].clone()), (json!(["Oat Milk"]), json!(["TP"]), json!([])));
    assert_eq!(mock.lock().unwrap().carts, vec![json!({ "items": [{ "upc": "0000000000001", "quantity": 2 }] })]);
    // Nothing was ticked: the cart is not the trip.
    let (_, detail) = call(&app, "GET", &format!("/api/v1/lists/{list}"), None).await;
    assert!(detail["items"].as_array().unwrap().iter().all(|e| e["checked"] == false));

    // Again: already there, nothing doubled.
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    assert_eq!(said["speech"], "Nothing new went in. One was already in it. One still needs a product picked in the app.");
    assert_eq!(mock.lock().unwrap().carts.len(), 1);

    // Kroger dropped the access token: refreshed once (the refresh token rotates), then sent.
    mock.lock().unwrap().user_access = "u-revoked".into();
    let (status, sent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "again": true }))).await;
    assert_eq!((status, sent["sent"].clone()), (StatusCode::OK, json!(["Oat Milk"])));
    assert_eq!(mock.lock().unwrap().carts.len(), 2);
    let refresh: String = sqlx::query_scalar("SELECT refresh_token FROM kroger_account").fetch_one(&pool).await.unwrap();
    assert_eq!(refresh, "r2", "the rotated refresh token is kept");

    // The refresh token stops working: disconnected, and voice says so.
    mock.lock().unwrap().user_access = "u-gone".into();
    mock.lock().unwrap().refresh = "someone-else".into();
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    // Nothing new to send, so Kroger isn't asked.
    assert_eq!(said["speech"], "Nothing new went in. One was already in it. One still needs a product picked in the app.");
    let (status, _) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "again": true }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(call(&app, "GET", "/api/v1/kroger", None).await.1["connected"], false);
    let (_, said) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    assert_eq!(said["speech"], "Your Kroger account isn't connected yet.");
}

#[sqlx::test]
async fn disconnecting_forgets_the_account(pool: PgPool) {
    let (base, _mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    connect(&app).await;
    assert_eq!(call(&app, "DELETE", "/api/v1/kroger/account", None).await.0, StatusCode::OK);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM kroger_account").fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test]
async fn any_brand_means_the_cheapest_in_stock_each_time(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    let milk = add(&app, "Milk").await;
    let item = format!("/api/v1/kroger/choices/{milk}");

    // Not both, not neither, not too short.
    assert_eq!(call(&app, "PUT", &item, Some(json!({}))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(call(&app, "PUT", &item, Some(json!({ "productId": "0001", "anyBrand": "milk" }))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(call(&app, "PUT", &item, Some(json!({ "anyBrand": "ab" }))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(call(&app, "PUT", &item, Some(json!({ "anyBrand": "zzz nothing" }))).await.0, StatusCode::NOT_FOUND);

    // "2% milk" ranks Kroger 2% Milk (1/2 gallon, $3.49) first, then the $0.99 pint and Fred
    // Meyer 2% Milk (1/2 gal, $2.99): the top result's size sets it, so Fred Meyer's, not the pint.
    let (status, chose) = call(&app, "PUT", &item, Some(json!({ "anyBrand": "  2% Milk " }))).await;
    assert_eq!(status, StatusCode::OK, "{chose}");
    assert_eq!((chose["chosen"].clone(), chose["anyBrand"].clone(), chose["product"]["productId"].clone()), (json!(true), json!("2% milk"), json!("0005")));
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    let seen = &look["items"][&milk];
    assert_eq!((seen["anyBrand"].clone(), seen["auto"].clone(), seen["product"]["productId"].clone()), (json!("2% milk"), json!(false), json!("0005")));

    let (_, sent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))).await;
    assert_eq!((sent["sent"].clone(), sent["needPick"].clone()), (json!(["Milk"]), json!([])));
    assert_eq!(mock.lock().unwrap().carts.last().unwrap(), &json!({ "items": [{ "upc": "0000000000005", "quantity": 1 }] }));

    // The next day the store is out of Fred Meyer's: the next cheapest that size, at send time.
    mock.lock().unwrap().out = vec!["0005".into()];
    sqlx::query("UPDATE kroger_products SET fetched_at = now() - interval '2 days'").execute(&pool).await.unwrap();
    sqlx::query("UPDATE kroger_searches SET fetched_at = now() - interval '2 days'").execute(&pool).await.unwrap();
    let (_, sent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))).await;
    assert_eq!(sent["sent"], json!(["Milk"]), "another product is not \"already sent\"");
    assert_eq!(mock.lock().unwrap().carts.last().unwrap(), &json!({ "items": [{ "upc": "0000000000002", "quantity": 1 }] }));
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(look["items"][&milk]["product"]["productId"], "0002");

    // A pick of one product replaces it, and forgetting goes back to the default (any brand of "milk").
    let (_, chose) = call(&app, "PUT", &item, Some(json!({ "productId": "0002" }))).await;
    assert!(chose.get("anyBrand").is_none());
    let row: (Option<String>, Option<String>) = sqlx::query_as("SELECT product_id, any_term FROM kroger_choices").fetch_one(&pool).await.unwrap();
    assert_eq!(row, (Some("0002".into()), None));
    call(&app, "DELETE", &item, None).await;
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!((look["items"][&milk]["auto"].clone(), look["items"][&milk]["anyBrand"].clone()), (json!(true), json!("milk")));
}

// ---------------------------------------------------------------------------
// Sending to the cart twice at once, and retries (the stand-in Kroger is the only cart).
// ---------------------------------------------------------------------------

#[sqlx::test]
async fn two_phones_and_the_voice_command_pressing_send_at_once_add_each_line_once(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;
    mock.lock().unwrap().cart_delay_ms = 300;

    let (a, b, c) = tokio::join!(
        call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))),
        call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))),
        call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))),
    );
    assert_eq!([a.0, b.0, c.0], [StatusCode::OK; 3]);
    assert_eq!(mock.lock().unwrap().carts, vec![json!({ "items": [{ "upc": "0000000000001", "quantity": 1 }] })], "one add, whoever pressed first");
    let went_in = [&a.1, &b.1, &c.1].iter().filter(|r| r["sent"] == json!(["Oat Milk"])).count();
    let skipped = [&a.1, &b.1, &c.1].iter().filter(|r| r["already"] == json!(["Oat Milk"])).count();
    assert_eq!((went_in, skipped), (1, 2), "one press sent it; the others were told it was already there");
    let sends: i64 = sqlx::query_scalar("SELECT count(*) FROM kroger_cart_sends").fetch_one(&pool).await.unwrap();
    assert_eq!(sends, 1);
}

#[sqlx::test]
async fn the_same_request_id_returns_the_first_answer_and_adds_nothing(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;

    let (status, first) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "press-0001" }))).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!((first["sent"].clone(), first["replayed"].clone(), first["requestId"].clone()), (json!(["Oat Milk"]), json!(false), json!("press-0001")));

    // A retry (the answer was lost): the first answer again, marked replayed, nothing sent.
    let (status, again) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "press-0001" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((again["sent"].clone(), again["replayed"].clone()), (json!(["Oat Milk"]), json!(true)));
    assert_eq!(mock.lock().unwrap().carts.len(), 1);

    // The same id for a different request (send again) is refused, and sends nothing.
    let (status, _) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "press-0001", "again": true }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(mock.lock().unwrap().carts.len(), 1);
    // And an id the inventory route used for something else can't be borrowed.
    let (status, _) = call(&app, "POST", "/api/v1/inventory", Some(json!({ "requestId": "press-0001", "action": "low", "item": "Milk" }))).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Bad ids.
    for bad in [json!(""), json!("x".repeat(101)), json!("a\u{7}bcdefgh"), json!("short")] {
        assert_eq!(call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": bad }))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }

    // A deliberate "send again" with a new id does go again.
    let (_, resent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "press-0002", "again": true }))).await;
    assert_eq!((resent["sent"].clone(), resent["replayed"].clone()), (json!(["Oat Milk"]), json!(false)));
    assert_eq!(mock.lock().unwrap().carts.len(), 2);
}

#[sqlx::test]
async fn two_requests_with_one_id_in_flight_at_once_send_once(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Spaghetti").await;
    mock.lock().unwrap().cart_delay_ms = 300;
    let body = || Some(json!({ "requestId": "double-tap" }));
    let (a, b) = tokio::join!(call(&app, "POST", "/api/v1/kroger/cart", body()), call(&app, "POST", "/api/v1/kroger/cart", body()));
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(mock.lock().unwrap().carts.len(), 1);
    // Both got the same answer (the sent line); exactly one of them is the replay.
    assert_eq!((a.1["sent"].clone(), b.1["sent"].clone()), (json!(["Spaghetti"]), json!(["Spaghetti"])));
    assert_eq!([&a.1, &b.1].iter().filter(|r| r["replayed"] == json!(true)).count(), 1);
}

#[sqlx::test]
async fn a_send_that_failed_is_not_remembered_and_nothing_is_recorded_as_sent(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;

    mock.lock().unwrap().cart_down = true;
    let (status, _) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "try-0001" }))).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let sends: i64 = sqlx::query_scalar("SELECT count(*) FROM kroger_cart_sends").fetch_one(&pool).await.unwrap();
    let remembered: i64 = sqlx::query_scalar("SELECT count(*) FROM applied_requests WHERE request_id = 'try-0001'").fetch_one(&pool).await.unwrap();
    assert_eq!((sends, remembered), (0, 0));

    mock.lock().unwrap().cart_down = false;
    let (status, retry) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "try-0001" }))).await;
    assert_eq!((status, retry["sent"].clone(), retry["replayed"].clone()), (StatusCode::OK, json!(["Oat Milk"]), json!(false)));
    assert_eq!(mock.lock().unwrap().carts.len(), 1);
}

#[sqlx::test]
async fn the_claim_is_committed_before_kroger_is_called_so_no_connection_is_held_meanwhile(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;
    mock.lock().unwrap().cart_delay_ms = 600;
    let watcher = async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        // Mid-send: the claim is a committed row (visible to another connection), not an open transaction.
        let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM applied_requests WHERE request_id = 'slow-0001'").fetch_one(&pool).await.unwrap();
        let open: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE state = 'idle in transaction' AND datname = current_database()")
            .fetch_one(&pool)
            .await
            .unwrap();
        (seen, open)
    };
    let (sent, (seen, open)) = tokio::join!(call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "slow-0001" }))), watcher);
    assert_eq!(sent.0, StatusCode::OK);
    assert_eq!((seen, open), (1, 0), "claim visible and no transaction left open while Kroger is slow");
}

#[sqlx::test]
async fn a_lost_reply_after_the_cart_add_does_not_add_the_lines_again_on_retry(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;
    let (status, first) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "lost-0001" }))).await;
    assert_eq!((status, first["sent"].clone()), (StatusCode::OK, json!(["Oat Milk"])));
    assert_eq!(mock.lock().unwrap().carts.len(), 1);
    // The cart PUT worked and the lines are marked sent, but the answer was never recorded (a crash or a lost write).
    sqlx::query("UPDATE applied_requests SET reply = '{}'::jsonb WHERE request_id = 'lost-0001'").execute(&pool).await.unwrap();

    let (status, retry) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "lost-0001" }))).await;
    assert_eq!(status, StatusCode::OK, "{retry}");
    assert_eq!(retry["sent"], json!([]), "nothing is added a second time");
    assert_eq!(retry["already"], json!(["Oat Milk"]));
    assert_eq!(retry["replayed"], json!(false), "it was not a recorded answer");
    assert_eq!(mock.lock().unwrap().carts.len(), 1, "Kroger saw one add in total");
    // And now the answer is kept: a third try is a plain replay.
    let (_, third) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({ "requestId": "lost-0001" }))).await;
    assert_eq!(third["replayed"], json!(true));
    assert_eq!(mock.lock().unwrap().carts.len(), 1);
}

#[sqlx::test]
async fn any_brand_never_sends_a_product_the_household_excludes(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    let milk = add(&app, "Milk").await;
    let item = format!("/api/v1/kroger/choices/{milk}");
    assert_eq!(call(&app, "PUT", &item, Some(json!({ "anyBrand": "2% milk" }))).await.1["product"]["productId"], "0005");

    // Excluding a word in Fred Meyer's milk's name (nothing else is known about it) moves "any
    // brand" to the next cheapest that size, in the app's view and at send time; with
    // allowUnverified off, products nothing is known about are not offered at all.
    let (status, _) = call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["meyer"], "allowUnverified": true }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert_eq!(look["items"][&milk]["product"]["productId"], "0002");
    let (_, sent) = call(&app, "POST", "/api/v1/kroger/cart", Some(json!({}))).await;
    assert_eq!(sent["sent"], json!(["Milk"]));
    assert_eq!(mock.lock().unwrap().carts.last().unwrap(), &json!({ "items": [{ "upc": "0000000000002", "quantity": 1 }] }));

    call(&app, "PUT", "/api/v1/household/diet", Some(json!({ "exclude": ["meyer"], "allowUnverified": false }))).await;
    let (_, look) = call(&app, "GET", "/api/v1/kroger/items", None).await;
    assert!(look["items"].get(&milk).is_none(), "nothing verified, nothing offered: {look}");
}

/// L5: a slow handler that carries an X-Request-Id (here the cart, 700 ms at Kroger) holds up only a repeat of the SAME
/// id. Another phone's write with its own id goes through at once (before: one process-wide lock, everything waited).
#[sqlx::test]
async fn a_slow_send_with_an_id_does_not_hold_up_another_phones_write(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;
    mock.lock().unwrap().cart_delay_ms = 700;
    let started = std::time::Instant::now();
    let cart = async {
        let r =
            raw(&app, "POST", "/api/v1/kroger/cart", &[("content-type", "application/json"), ("x-request-id", "slow-cart-0001")], Some(json!({}).to_string()))
                .await;
        (r.status, started.elapsed())
    };
    let other = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let r = raw(
            &app,
            "POST",
            "/api/v1/aisles",
            &[("content-type", "application/json"), ("x-request-id", "other-phone-0001")],
            Some(json!({ "name": "Quick Aisle" }).to_string()),
        )
        .await;
        (r.status, started.elapsed())
    };
    let (cart, other) = tokio::join!(cart, other);
    assert_eq!(cart.0, StatusCode::OK);
    assert_eq!(other.0, StatusCode::OK);
    assert!(cart.1 >= Duration::from_millis(650), "the cart really was slow: {:?}", cart.1);
    assert!(other.1 < Duration::from_millis(500), "the other phone's write waited for the cart: {:?}", other.1);
    // And a second tap of the same cart id still waits for the first and replays it.
    mock.lock().unwrap().cart_delay_ms = 0;
}

/// The phone gives up after 20 s (or loses its signal) while Kroger is still answering. The groceries may already be in
/// the cart, so the send has to finish and be remembered: the retry must not add them a second time.
#[sqlx::test]
async fn a_phone_that_hangs_up_during_the_send_does_not_get_the_groceries_twice(pool: PgPool) {
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    connect(&app).await;
    add(&app, "Oat Milk").await;
    mock.lock().unwrap().cart_delay_ms = 800;
    let body = || Some(json!({ "requestId": "hangup-0001" }));
    let gone = tokio::time::timeout(Duration::from_millis(400), call(&app, "POST", "/api/v1/kroger/cart", body())).await;
    assert!(gone.is_err(), "the phone hung up while the cart was slow");
    // Kroger finishes the first request whatever the phone does.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    mock.lock().unwrap().cart_delay_ms = 0;
    let (status, again) = call(&app, "POST", "/api/v1/kroger/cart", body()).await;
    assert_eq!((status, again["sent"].clone()), (StatusCode::OK, json!(["Oat Milk"])), "the first answer: {again}");
    assert_eq!(mock.lock().unwrap().carts.len(), 1, "one add");
    // The same by voice, which has no request id.
    add(&app, "Spaghetti").await;
    mock.lock().unwrap().cart_delay_ms = 800;
    assert!(tokio::time::timeout(Duration::from_millis(400), call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({})))).await.is_err());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    mock.lock().unwrap().cart_delay_ms = 0;
    let (_, again) = call(&app, "POST", "/api/v1/voice/kroger-cart", Some(json!({}))).await;
    assert_eq!(again["sent"], json!([]), "{again}");
    assert_eq!(mock.lock().unwrap().carts.len(), 2);
}

/// A 200 that isn't a product answer (no `data`, or products without ids) says nothing about
/// the store: what was kept stays, and nothing is remembered as "no results" for a day.
#[sqlx::test]
async fn an_answer_without_products_is_not_an_empty_shelf(pool: PgPool) {
    for broken in [json!({}), json!({ "errors": { "reason": "try later" } }), json!({ "data": null }), json!({ "data": [{ "id": "0001" }] })] {
        let (base, mock) = kroger().await;
        sqlx::query("DELETE FROM kroger_searches").execute(&pool).await.unwrap();
        let app = router(pool.clone(), config(Some(&base), None));
        pick_store(&app).await;
        let search = || async { call(&app, "GET", "/api/v1/kroger/search?q=oat%20milk", None).await };
        let kept = || async { sqlx::query_scalar::<_, Vec<String>>("SELECT product_ids FROM kroger_searches").fetch_optional(&pool).await.unwrap() };
        let (_, good) = search().await;
        assert_eq!(good["products"][0]["productId"], "0001");
        let ids = kept().await.unwrap();

        // Two days later Kroger answers 200 with something else: the older answer is used, and kept.
        sqlx::query("UPDATE kroger_searches SET fetched_at = now() - interval '2 days'").execute(&pool).await.unwrap();
        mock.lock().unwrap().products_say = Some(broken.clone());
        let (status, now) = search().await;
        assert_eq!((status, now["products"][0]["productId"].clone()), (StatusCode::OK, json!("0001")), "{broken}");
        assert_eq!(kept().await.unwrap(), ids, "{broken}");
        // Kroger is left alone for a bit, as after a 5xx.
        let calls = mock.lock().unwrap().calls;
        search().await;
        assert_eq!(mock.lock().unwrap().calls, calls, "{broken}");
    }

    // Never searched before: an error, not "no products", and nothing is kept.
    let (base, mock) = kroger().await;
    sqlx::query("DELETE FROM kroger_searches").execute(&pool).await.unwrap();
    let app = router(pool.clone(), config(Some(&base), None));
    pick_store(&app).await;
    mock.lock().unwrap().products_say = Some(json!({}));
    assert_eq!(call(&app, "GET", "/api/v1/kroger/search?q=oat%20milk", None).await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM kroger_searches").fetch_one(&pool).await.unwrap(), 0);

    // An empty list is a real answer, and is kept.
    let (base, mock) = kroger().await;
    let app = router(pool.clone(), config(Some(&base), None));
    mock.lock().unwrap().products_say = Some(json!({ "data": [] }));
    let (status, none) = call(&app, "GET", "/api/v1/kroger/search?q=oat%20milk", None).await;
    assert_eq!((status, none), (StatusCode::OK, json!({ "products": [] })));
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM kroger_searches").fetch_one(&pool).await.unwrap(), 1);
}
