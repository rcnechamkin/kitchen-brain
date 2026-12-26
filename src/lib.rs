pub mod diet;
pub mod enrich;
pub mod error;
mod idem;
pub mod jobs;
pub mod keys;
pub mod kroger;
pub mod names;
pub mod ocr;
pub mod products;
pub mod receipts;
pub mod recipes;
pub mod reconcile;
pub mod replenish;
pub mod scan;
pub mod store;
pub mod substitutes;
pub mod voice;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::Extension;
use axum::{Json, Router};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower_http::services::ServeDir;
use uuid::Uuid;

use error::{AppError, AppResult};
use store::{Source, Stock};

#[derive(Clone)]
pub struct Config {
    /// Where voice adds and pantry "out" taps go when no list is named.
    pub default_list: String,
    /// Built phone app (web/dist).
    pub web_dir: PathBuf,
    /// If set, every /api/ route requires it in the X-API-Key header (S-11):
    /// the phones, Home Assistant and Kern all send it. /healthz and the app's
    /// own files stay open.
    pub api_key: Option<String>,
    /// Where the Kern tab talks to kern-core, e.g. `https://kern.example.net`
    /// (an origin: scheme, host, port, no path). None hides the Kern tab's
    /// connection and keeps the page's CSP to 'self'.
    pub kern_origin: Option<String>,
    /// The Kroger app's keys (secrets/kroger.env). None keeps the Kroger integration off:
    /// its routes say 404 and the phone app shows nothing of it.
    pub kroger: Option<kroger::Settings>,
    /// The household's IANA time zone (`KB_TZ`), used to read a receipt time that carries no offset.
    pub tz: String,
}

/// Largest request body, with or without `X-Request-Id` (axum's own default, written down so `idem` can't drift from it).
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// Where the household is, unless `KB_TZ` says otherwise.
pub const DEFAULT_TZ: &str = "America/Los_Angeles";

#[derive(Clone)]
pub(crate) struct App {
    pub(crate) db: PgPool,
    pub(crate) cfg: Arc<Config>,
    csp: HeaderValue,
    pub(crate) kroger: Option<Arc<kroger::Kroger>>,
    pub(crate) keys: Arc<keys::KeyRing>,
    /// Takes turns per `X-Request-Id`: the same id waits for the first, different ids never wait for each other (see `idem`).
    pub(crate) idem_turn: Arc<idem::KeyedLocks>,
    /// Photo receipts: where photos live, tesseract, the optional job runner.
    pub(crate) scan: Arc<scan::ScanCfg>,
}

/// The inline style in index.html (paints the background before style.css loads).
/// `web/test` checks this matches the file.
pub const INLINE_STYLE_HASH: &str = "sha256-LqiMUfnUIr2WJyXH/ji+9RItQA3F26WdOY0h6TiJd68=";

/// SA-41: the page may only load its own scripts, styles and images. Model output
/// in the Kern tab is drawn as text, and no remote image can ever be fetched.
pub fn content_security_policy(kern_origin: Option<&str>) -> String {
    let kern = kern_origin.map(|o| format!(" {o}")).unwrap_or_default();
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' '{INLINE_STYLE_HASH}'; img-src 'self'; font-src 'self'; \
         connect-src 'self'{kern}; manifest-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'none'; \
         form-action 'self'; frame-ancestors 'none'"
    )
}

/// A Kern origin is only scheme://host[:port]: anything else would widen the CSP.
pub fn valid_origin(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let bare = matches!(url.scheme(), "https" | "http")
        && url.host_str().is_some()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    bare.then(|| url.origin().ascii_serialization())
}

#[derive(Deserialize)]
struct AddBody {
    #[serde(default)]
    item: String,
    list: Option<String>,
    quantity: Option<i32>,
    /// Set by Home Assistant for sentences that carry no list word ("out of X", "we need X"): such a
    /// sentence may be ordinary talk ("out of curiosity"), so it never creates a new item.
    #[serde(default)]
    strict: Option<Value>,
}

/// "yes", "true" or true: how HA's template and a JSON client both say it.
fn is_strict(v: &Option<Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim().to_lowercase().as_str(), "yes" | "true" | "1"),
        _ => false,
    }
}

#[derive(Deserialize)]
struct SetBody {
    name: String,
    items: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryBody {
    checked: Option<bool>,
    quantity: Option<i32>,
    note: Option<String>,
    list_id: Option<Uuid>,
    /// The store it was ticked in, for a line shown there from another store's list.
    at: Option<Uuid>,
}

/// Tells "field left out" (None) from "field set to null" (Some(None)).
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemBody {
    name: Option<String>,
    aisle_id: Option<Uuid>,
    staple: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    usual_list_id: Option<Option<Uuid>>,
    /// The set of usual stores (null or [] = any store).
    #[serde(default, deserialize_with = "present")]
    usual_list_ids: Option<Option<Vec<Uuid>>>,
    usual_quantity: Option<i32>,
    #[serde(default, deserialize_with = "present")]
    category_id: Option<Option<Uuid>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum StockBody {
    Unknown,
    Stocked,
    Low,
    Out,
    Bought,
    /// "We have it", said on purpose: logged even if it was already Have.
    Have,
}

#[derive(Deserialize)]
struct EventsQuery {
    limit: Option<i64>,
}

#[derive(Deserialize)]
struct StockReq {
    state: StockBody,
}

pub fn router(db: PgPool, cfg: Config) -> Router {
    router_with_keys(db, cfg, keys::KeyRing::default())
}

/// `router` plus scoped keys (`keys.rs`). With an empty ring it is the same router.
pub fn router_with_keys(db: PgPool, cfg: Config, keys: keys::KeyRing) -> Router {
    router_full(db, cfg, keys, Arc::new(scan::ScanCfg::from_env()))
}

/// Everything configurable, including the photo pipeline (tests pass their own).
pub fn router_full(db: PgPool, mut cfg: Config, keys: keys::KeyRing, scan: Arc<scan::ScanCfg>) -> Router {
    let web = Router::new().fallback_service(ServeDir::new(&cfg.web_dir).append_index_html_on_directories(true)).layer(middleware::from_fn(revalidated));
    cfg.kern_origin = cfg.kern_origin.as_deref().and_then(valid_origin);
    let csp = HeaderValue::from_str(&content_security_policy(cfg.kern_origin.as_deref())).expect("csp is ascii");
    let kroger = cfg.kroger.clone().map(|s| Arc::new(kroger::Kroger::new(s)));
    let app = App { db, cfg: Arc::new(cfg), csp, kroger, keys: Arc::new(keys), idem_turn: Arc::default(), scan };
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/lists", get(lists).post(create_list))
        .route("/api/v1/lists/{id}", get(list).patch(update_list).delete(delete_list))
        .route("/api/v1/categories", get(categories).post(create_category))
        .route("/api/v1/categories/{id}", patch(update_category).delete(delete_category))
        .route("/api/v1/lists/{id}/items", post(add_to_list))
        .route("/api/v1/lists/{id}/remove", post(list_remove))
        .route("/api/v1/voice/add", post(voice_add))
        .route("/api/v1/voice/have", post(voice_have))
        .route("/api/v1/voice/low", post(voice_low))
        .route("/api/v1/voice/bought", post(voice_bought))
        .route("/api/v1/voice/remove", post(voice_remove))
        .route("/api/v1/voice/list", post(voice_list))
        .route("/api/v1/voice/check", post(voice_check))
        .route("/api/v1/voice/running-low", post(voice_running_low))
        .route("/api/v1/voice/move", post(voice_move))
        .route("/api/v1/voice/clear", post(voice_clear))
        .route("/api/v1/voice/sentences.yaml", get(voice_sentences))
        .route("/api/v1/aisles", get(aisles).post(create_aisle))
        .route("/api/v1/aisles/{id}", patch(update_aisle).delete(delete_aisle))
        .route("/api/v1/items/{id}", patch(update_item))
        .route("/api/v1/stock/baseline", post(baseline))
        .route("/api/v1/entries/{id}", patch(update_entry))
        .route("/api/v1/entries/{id}", delete(delete_entry))
        .route("/api/v1/items", get(item_names))
        .route("/api/v1/stock", get(pantry).post(keep))
        .route("/api/v1/stock/{id}", post(set_stock))
        .route("/api/v1/stats", get(stats))
        .route("/api/v1/rhythm", get(rhythm))
        .route("/api/v1/events", get(events))
        .route("/api/v1/sets", get(sets).post(save_set))
        .route("/api/v1/sets/{id}", delete(delete_set))
        .route("/api/v1/shopping", get(shopping).delete(done_shopping))
        .route("/api/v1/export", get(export))
        .route("/api/v1/inventory", get(inventory_look).post(inventory_change))
        .route("/api/v1/inventory/undo", post(inventory_undo))
        .route("/api/v1/recipes", get(recipe_list).post(recipe_create))
        .route("/api/v1/recipes/examples", post(recipe_examples))
        .route("/api/v1/recipes/makeable", get(makeable))
        .route("/api/v1/recipes/import", post(recipe_import))
        .route("/api/v1/recipes/{id}", get(recipe_get).put(recipe_update).delete(recipe_delete))
        .route("/api/v1/tonight", get(tonight_view).put(tonight_pick).delete(tonight_clear))
        .route("/api/v1/undo-last-add", post(undo_last_add))
        .route("/api/v1/voice/undo", post(undo_last_add))
        .route("/api/v1/voice/tonight", post(voice_tonight))
        .route("/api/v1/kern", get(kern_config))
        .merge(kroger::routes())
        .merge(products::routes())
        .merge(substitutes::routes())
        .merge(diet::routes())
        .merge(receipts::routes())
        .merge(scan::routes())
        .merge(replenish::routes())
        .fallback_service(web)
        .layer(axum::extract::DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn_with_state(app.clone(), idem::replay))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// The app's own files. Each load asks whether they changed (`no-cache` and an ETag of the bytes), so a phone never runs
/// an old file after a deploy; only the font, which never changes under its name, is kept. No `Last-Modified`: from a date
/// alone a browser guesses how long not to ask.
async fn revalidated(mut req: Request, next: Next) -> Response {
    let method = req.method().clone();
    if method != Method::GET && method != Method::HEAD {
        return next.run(req).await;
    }
    let font = req.uri().path().ends_with(".woff2");
    let held = req.headers().get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).map(str::to_string);
    // Only the ETag counts; and the whole file is read, to make it.
    for name in [header::IF_NONE_MATCH, header::IF_MODIFIED_SINCE, header::IF_UNMODIFIED_SINCE, header::IF_MATCH, header::IF_RANGE, header::RANGE] {
        req.headers_mut().remove(name);
    }
    *req.method_mut() = Method::GET;
    let res = next.run(req).await;
    let (mut parts, body) = res.into_parts();
    if parts.status != StatusCode::OK {
        return Response::from_parts(parts, Body::new(body));
    }
    let Ok(bytes) = axum::body::to_bytes(Body::new(body), usize::MAX).await else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hasher::write(&mut hash, &bytes);
    let tag = format!("\"{:016x}-{:x}\"", std::hash::Hasher::finish(&hash), bytes.len());
    parts.headers.remove(header::LAST_MODIFIED);
    parts.headers.remove(header::ACCEPT_RANGES);
    parts.headers.insert(header::ETAG, HeaderValue::from_str(&tag).expect("an etag is ascii"));
    let keep = if font { "public, max-age=31536000, immutable" } else { "no-cache" };
    parts.headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(keep));
    if held.is_some_and(|h| h.split(',').any(|t| t.trim().trim_start_matches("W/") == tag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }
    parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
    Response::from_parts(parts, if method == Method::HEAD { Body::empty() } else { Body::from(bytes) })
}

/// The schema, brought up to date. A database a newer build has migrated is left as it is rather than refused, so this
/// build can be gone back to. (Builds before 0041 do refuse: delete that row first, see its file.)
pub async fn migrate(db: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let mut m = sqlx::migrate!("./migrations");
    m.set_ignore_missing(true);
    m.run(db).await
}

/// Every response: the key check for /api/, and the page's security headers.
async fn guard(State(app): State<App>, mut req: Request, next: Next) -> Response {
    if req.uri().path().starts_with("/api/") {
        match identify(&app, req.headers()) {
            Err(refused) => return refused.into_response(),
            Ok(Some(k)) => {
                if k.scope == keys::Scope::Read && !keys::is_read_request(req.method(), req.uri().path()) {
                    return (StatusCode::FORBIDDEN, Json(json!({ "detail": "this key can only read" }))).into_response();
                }
                if k.scope == keys::Scope::Read {
                    req.extensions_mut().insert(keys::HideWho);
                }
                if k.scope == keys::Scope::Person {
                    if let Ok(v) = HeaderValue::from_str(&k.name) {
                        req.headers_mut().insert("x-who", v);
                    }
                }
            }
            Ok(None) => {}
        }
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    // A page that needs a wider form-action (the Kroger connect page) sets its own.
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(app.csp.clone());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    res
}

fn clean(item: &str) -> AppResult<&str> {
    let item = item.trim();
    if item.is_empty() || item.chars().count() > 120 {
        return Err(AppError::Invalid("item must be 1-120 characters"));
    }
    // NUL can't go in a Postgres text column (it was a 500); no other control characters either.
    if item.chars().any(char::is_control) {
        return Err(AppError::Invalid("item can't contain control characters"));
    }
    Ok(item)
}

async fn healthz(State(app): State<App>) -> AppResult<Json<Value>> {
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM items").fetch_one(&app.db).await?;
    Ok(Json(json!({ "status": "ok", "db": true, "items": items, "kroger": app.kroger.is_some() })))
}

/// The name the phone gave itself (X-Who, percent-encoded), or empty.
pub(crate) fn who(headers: &HeaderMap) -> String {
    let raw = headers.get("x-who").and_then(|v| v.to_str().ok()).unwrap_or("").as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (raw[i], hex) {
            (b'%', Some(byte)) => {
                bytes.push(byte);
                i += 3;
            }
            (byte, _) => {
                bytes.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).trim().chars().take(30).collect()
}

/// Same bytes, compared in time that doesn't depend on where they differ.
pub(crate) fn same_key(given: &[u8], expected: &[u8]) -> bool {
    given.len() == expected.len() && given.iter().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Who is calling: `Ok(None)` for the household key or an open API, `Ok(Some(entry))` for a scoped key.
fn identify<'a>(app: &'a App, headers: &HeaderMap) -> AppResult<Option<&'a keys::KeyEntry>> {
    let given = headers.get("x-api-key").map(|v| v.as_bytes()).unwrap_or_default();
    if let Some(expected) = &app.cfg.api_key {
        if same_key(given, expected.as_bytes()) {
            return Ok(None);
        }
    }
    if let Some(k) = app.keys.find(given) {
        return Ok(Some(k));
    }
    if app.cfg.api_key.is_none() && app.keys.is_empty() {
        Ok(None)
    } else {
        Err(AppError::Unauthorized)
    }
}

fn authorize(app: &App, headers: &HeaderMap) -> AppResult<()> {
    identify(app, headers).map(|_| ())
}

/// The list a voice command named, if it named one. Spoken names are loose
/// ("the Fred Meyers list", "Natural Grocer's"); "shopping" or a name that
/// matches no store means no store in particular.
async fn named_list(app: &App, name: Option<&str>) -> AppResult<Option<store::ListSummary>> {
    let key = |s: &str| -> String {
        let plain: String = names::spoken(s).chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').collect();
        let words: Vec<&str> = plain.split_whitespace().filter(|w| !matches!(*w, "the" | "my" | "list" | "store")).collect();
        words.join(" ")
    };
    let asked = key(name.unwrap_or(""));
    if asked.is_empty() || voice::ANY_LIST.contains(&asked.as_str()) {
        return Ok(None);
    }
    let lists = store::lists(&app.db).await?;
    let bare = |s: &str| s.trim_end_matches('s').to_string();
    let found = lists
        .iter()
        .position(|l| key(&l.name) == asked)
        .or_else(|| lists.iter().position(|l| bare(&key(&l.name)) == bare(&asked)))
        .or_else(|| names::closest(&asked, &lists.iter().map(|l| key(&l.name)).collect::<Vec<_>>()));
    match found {
        Some(at) => Ok(lists.into_iter().nth(at)),
        None => Ok(None),
    }
}

async fn default_list(app: &App) -> AppResult<store::ListSummary> {
    store::main_list(&app.db, &app.cfg.default_list).await
}

/// Voice / NFC / buttons: "I'm out of X", optionally naming a list.
/// The reply includes `speech`, the sentence to say back.
async fn voice_add(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    // A bare "out of X" naming nothing the catalog knows is probably not about groceries: say so, write nothing.
    let whole_known = store::heard_known(&app.db, asked).await?;
    if !whole_known {
        match plan_add(&app, asked, is_strict(&body.strict)).await? {
            AddPlan::Many(parts) => return voice_add_many(&app, &headers, &body, parts).await,
            AddPlan::Unclear => return Ok(Json(json!({ "result": "unclear", "known": false, "speech": voice::unclear_add(asked) }))),
            AddPlan::One => {}
        }
    }
    if is_strict(&body.strict) && !whole_known {
        return Ok(Json(json!({ "result": "unknown", "known": false, "speech": voice::not_known_add(asked) })));
    }
    let named = named_list(&app, body.list.as_deref()).await?;
    let fallback = default_list(&app).await?;
    let added = store::add(&app.db, named.as_ref(), &fallback, asked, body.quantity, Source::Voice, &who(&headers)).await?;
    let speech = voice::added(&added.item.name, &added.list, added.result == "already_on_list", added.known);
    let mut reply = serde_json::to_value(&added).unwrap_or_else(|_| json!({}));
    reply["speech"] = json!(speech);
    Ok(Json(reply))
}

enum AddPlan {
    /// The phrase is one item (a name, a product said with an "and", or a known name).
    One,
    /// Several items, each its own name.
    Many(Vec<String>),
    /// A list that cannot be told apart safely: nothing is written, the reply asks again.
    Unclear,
}

/// Is "add X" one item or several, for a phrase that is not itself a known item? Never guesses its way into junk:
///   1. every part (split at commas and "and", an Oxford comma counts once) is a known item -> several ("salt and pepper",
///      "eggs, and milk");
///   2. else a product said with an "and" stays whole ("half and half", "mac and cheese", "salt and vinegar chips");
///   3. a broken list ("eggs and and milk", a trailing "and", more than eight parts) -> unclear;
///   4. a bare sentence (strict) goes on to `voice_add_many`, which writes only when every part is known;
///   5. an explicit "add ... to the list" makes a new item only from a part that is plausibly one (`names::plausible_new_item`:
///      not a fragment, not a run of known items with nothing between them like "eggs milk"); otherwise -> unclear.
async fn plan_add(app: &App, asked: &str, strict: bool) -> AppResult<AddPlan> {
    let loose = names::split_spoken(asked);
    if loose.len() > 1 && all_known(app, &loose).await? {
        return Ok(AddPlan::Many(loose));
    }
    let parts = names::split_spoken_whole_products(asked);
    if parts.len() < 2 {
        return Ok(if names::looks_like_list(asked, true) { AddPlan::Unclear } else { AddPlan::One });
    }
    if strict || all_known(app, &parts).await? {
        return Ok(AddPlan::Many(parts));
    }
    let words = store::item_keys(&app.db).await?;
    let known_word = |w: &str| names::variants(w).iter().any(|v| words.contains(v));
    for p in &parts {
        if !store::heard_known(&app.db, p).await? && !names::plausible_new_item(p, &known_word) {
            return Ok(AddPlan::Unclear);
        }
    }
    Ok(AddPlan::Many(parts))
}

async fn all_known(app: &App, parts: &[String]) -> AppResult<bool> {
    for p in parts {
        if !store::heard_known(&app.db, p).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// "Add eggs and milk to the list": each name is its own item. Only when the whole phrase is not itself a
/// known item ("mac and cheese"). A bare sentence (strict) adds only items the catalog already knows.
async fn voice_add_many(app: &App, headers: &HeaderMap, body: &AddBody, parts: Vec<String>) -> AppResult<Json<Value>> {
    if is_strict(&body.strict) {
        for p in &parts {
            if !store::heard_known(&app.db, p).await? {
                return Ok(Json(json!({ "result": "unknown", "known": false, "speech": voice::not_known_add(p) })));
            }
        }
    }
    let named = named_list(app, body.list.as_deref()).await?;
    let fallback = default_list(app).await?;
    let mut done: Vec<store::Added> = vec![];
    for p in &parts {
        done.push(store::add(&app.db, named.as_ref(), &fallback, p, body.quantity, Source::Voice, &who(headers)).await?);
    }
    let said: Vec<voice::AddedOne> =
        done.iter().map(|a| voice::AddedOne { item: &a.item.name, list: &a.list, already: a.result == "already_on_list", known: a.known }).collect();
    Ok(Json(json!({ "result": "added", "items": done, "speech": voice::added_many(&said) })))
}

/// Voice: "we have X".
async fn voice_have(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let name = store::stock_by_name(&app.db, asked, Stock::Stocked, &default_list(&app).await?).await?;
    Ok(Json(json!({ "found": name.is_some(), "speech": voice::have(name.as_deref(), asked) })))
}

/// Voice: "we're running low on X".
async fn voice_low(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let name = store::stock_by_name(&app.db, asked, Stock::Low, &default_list(&app).await?).await?;
    Ok(Json(json!({ "found": name.is_some(), "speech": voice::low(name.as_deref(), asked) })))
}

/// Voice: "we bought X" (picked it up without it being on a list).
async fn voice_bought(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let name = store::bought_by_name(&app.db, asked).await?;
    Ok(Json(json!({ "found": name.is_some(), "speech": voice::bought(name.as_deref(), asked) })))
}

/// Voice: "take X off the list", or off one store's list.
async fn voice_remove(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let named = named_list(&app, body.list.as_deref()).await?;
    let found = store::remove_by_name(&app.db, asked, named.as_ref().map(|l| l.id)).await?;
    let speech = voice::removed(found.as_ref().map(|(name, removed)| (name.as_str(), *removed)), asked, named.as_ref().map(|l| l.name.as_str()));
    Ok(Json(json!({ "removed": found.is_some_and(|(_, removed)| removed), "speech": speech })))
}

/// Voice: "move X to the Y list". The store has to be one Kitchen Brain knows.
async fn voice_move(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let Some(to) = named_list(&app, body.list.as_deref()).await? else {
        return Ok(Json(json!({ "moved": false, "speech": voice::no_store(body.list.as_deref().unwrap_or("")) })));
    };
    let done = store::move_by_name(&app.db, asked, &to, &who(&headers)).await?;
    Ok(Json(json!({ "moved": done != store::Moved::Unknown, "speech": voice::moved(&done, asked, &to.name) })))
}

/// Voice: "clear the Y list". Only a named store's list; what was waiting is saved as a set.
async fn voice_clear(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let Some(list) = named_list(&app, body.list.as_deref()).await? else {
        return Ok(Json(json!({ "cleared": [], "speech": voice::no_store(body.list.as_deref().unwrap_or("")) })));
    };
    let open = store::clear_list(&app.db, &list, &who(&headers)).await?;
    let speech = voice::cleared(&list.name, &open);
    Ok(Json(json!({ "cleared": open, "speech": speech })))
}

/// Voice: "what's on the list".
async fn voice_list(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let target = match named_list(&app, body.list.as_deref()).await? {
        Some(list) => list,
        None => default_list(&app).await?,
    };
    let detail = store::list(&app.db, target.id).await?;
    // What can be bought there: its own lines, then ones on other lists that any store (or this one) sells.
    let open: Vec<String> = detail.items.into_iter().filter(|e| !e.checked).chain(detail.also_here).map(|e| e.name).collect();
    Ok(Json(json!({ "list": detail.name, "items": open, "speech": voice::read_list(&detail.name, &open) })))
}

/// Voice: "do we have X?" Changes nothing.
async fn voice_check(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let look = store::look_by_name(&app.db, asked).await?;
    let speech = voice::check(look.as_ref().map(|l| (l.name.as_str(), l.state.as_str(), l.on_list.as_deref())), asked);
    Ok(Json(json!({ "found": look.is_some(), "state": look.as_ref().map(|l| l.state.clone()), "speech": speech })))
}

/// Voice: "what's running low?" Changes nothing.
async fn voice_running_low(State(app): State<App>, headers: HeaderMap) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let (low, out) = store::low_and_out(&app.db).await?;
    Ok(Json(json!({ "low": low, "out": out, "speech": voice::running_low(&low, &out) })))
}

/// Phrase file for the speech recognizer, rebuilt from the current catalog.
async fn voice_sentences(State(app): State<App>) -> AppResult<impl IntoResponse> {
    let names = store::item_names(&app.db).await?;
    let stores: Vec<String> = store::lists(&app.db).await?.into_iter().map(|l| l.name).collect();
    Ok(([(header::CONTENT_TYPE, "text/yaml; charset=utf-8")], voice::sentences_yaml(&names, &stores)))
}

async fn lists(State(app): State<App>) -> AppResult<Json<Vec<store::ListSummary>>> {
    Ok(Json(store::lists(&app.db).await?))
}

/// One list, by id (the phones) or by store name (other programs: Kern's
/// `kitchen_list_get`). `main`, `shopping`, `grocery` mean the main store's list.
async fn list(State(app): State<App>, hide: Option<Extension<keys::HideWho>>, Path(id): Path<String>) -> AppResult<Json<store::ListDetail>> {
    let id = resolve_list(&app, &id).await?;
    let mut detail = store::list(&app.db, id).await?;
    if hide.is_some() {
        for e in detail.items.iter_mut().chain(detail.also_here.iter_mut()) {
            e.added_by.clear();
            e.checked_by.clear();
        }
    }
    Ok(Json(detail))
}

/// A list id, or a store name matched the way voice matches spoken store names.
async fn resolve_list(app: &App, raw: &str) -> AppResult<Uuid> {
    if let Ok(id) = Uuid::parse_str(raw.trim()) {
        return Ok(id);
    }
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(AppError::Invalid("list must be a list id or a store name"));
    }
    let key = names::key(name);
    if key == "main" || voice::ANY_LIST.contains(&key.as_str()) {
        return Ok(default_list(app).await?.id);
    }
    match named_list(app, Some(name)).await? {
        Some(l) => Ok(l.id),
        None => Err(AppError::NotFound("no such list")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoveBody {
    request_id: String,
    items: Vec<String>,
}

/// For other programs (Kern's `kitchen_list_remove`): take items off one list,
/// once per request id (the same record as `/api/v1/inventory`). Needs the API
/// key when one is set. See `store::remove_from_list`.
async fn list_remove(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>, Json(raw): Json<Value>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let body: RemoveBody = serde_json::from_value(raw.clone()).map_err(|_| AppError::Invalid("body must be {requestId, items: [names]}"))?;
    let rid = request_id(&body.request_id)?;
    if body.items.is_empty() || body.items.len() > store::MAX_REMOVE {
        return Err(AppError::Invalid("items must hold 1-20 names"));
    }
    let items: Vec<&str> = body.items.iter().map(|i| clean(i)).collect::<AppResult<_>>()?;
    let list_id = resolve_list(&app, &id).await?;
    // The list is part of the request: the same id for another list is a conflict.
    let mut request = raw;
    request["listId"] = json!(list_id);
    Ok(Json(store::remove_from_list(&app.db, rid, &request, list_id, &items, &who(&headers)).await?))
}

async fn add_to_list(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<AddBody>) -> AppResult<Json<store::Added>> {
    let detail = store::list(&app.db, id).await?;
    let target = store::ListSummary { id: detail.id, name: detail.name, main: false };
    Ok(Json(store::add(&app.db, Some(&target), &target, clean(&body.item)?, body.quantity, Source::App, &who(&headers)).await?))
}

async fn update_entry(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<EntryBody>) -> AppResult<Json<Value>> {
    if body.quantity.is_some() || body.note.is_some() || body.list_id.is_some() {
        store::update_entry(&app.db, id, body.quantity, body.note.as_deref(), body.list_id).await?;
    }
    if let Some(checked) = body.checked {
        store::set_checked(&app.db, id, checked, &who(&headers), body.at).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn update_item(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<ItemBody>) -> AppResult<Json<Value>> {
    let patch = store::ItemPatch {
        name: body.name,
        aisle_id: body.aisle_id,
        staple: body.staple,
        usual_list_id: body.usual_list_id,
        usual_list_ids: body.usual_list_ids.map(Option::unwrap_or_default),
        usual_quantity: body.usual_quantity,
        category_id: body.category_id,
    };
    store::update_item(&app.db, id, patch).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn aisles(State(app): State<App>) -> AppResult<Json<Vec<store::Aisle>>> {
    Ok(Json(store::aisles(&app.db).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AisleBody {
    name: Option<String>,
    /// Where to put it (only to put a deleted aisle back); else just before Other.
    position: Option<i32>,
    /// Items to move into it (to undo a delete).
    #[serde(default)]
    items: Vec<Uuid>,
    /// -1 earlier in the store, +1 later.
    shift: Option<i32>,
    /// The category its things are in (null = Other).
    #[serde(default, deserialize_with = "present")]
    category_id: Option<Option<Uuid>>,
}

async fn create_aisle(State(app): State<App>, Json(body): Json<AisleBody>) -> AppResult<Json<store::Aisle>> {
    let name = body.name.as_deref().ok_or(AppError::Invalid("aisle name must be 1-40 characters"))?;
    Ok(Json(store::create_aisle(&app.db, name, body.position, &body.items).await?))
}

async fn update_aisle(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<AisleBody>) -> AppResult<Json<store::Aisle>> {
    if let Some(category) = body.category_id {
        store::set_aisle_category(&app.db, id, category).await?;
    }
    Ok(Json(store::update_aisle(&app.db, id, body.name.as_deref(), body.shift).await?))
}

#[derive(Deserialize)]
struct StoreBody {
    name: Option<String>,
    /// Only to put a deleted store back where it was.
    position: Option<i32>,
    /// -1 one tab earlier, +1 later.
    shift: Option<i32>,
    /// true makes it the main store.
    main: Option<bool>,
}

async fn create_list(State(app): State<App>, Json(body): Json<StoreBody>) -> AppResult<Json<store::ListSummary>> {
    let name = body.name.as_deref().ok_or(AppError::Invalid("store name must be 1-40 characters"))?;
    Ok(Json(store::create_list(&app.db, name, body.position).await?))
}

async fn update_list(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<StoreBody>) -> AppResult<Json<store::ListSummary>> {
    Ok(Json(store::update_list(&app.db, id, body.name.as_deref(), body.shift, body.main).await?))
}

async fn delete_list(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<store::DeletedList>> {
    Ok(Json(store::delete_list(&app.db, id, &app.cfg.default_list).await?))
}

async fn categories(State(app): State<App>) -> AppResult<Json<Vec<store::Category>>> {
    Ok(Json(store::categories(&app.db).await?))
}

async fn create_category(State(app): State<App>, Json(body): Json<AisleBody>) -> AppResult<Json<store::Category>> {
    let name = body.name.as_deref().ok_or(AppError::Invalid("category name must be 1-40 characters"))?;
    Ok(Json(store::create_category(&app.db, name, body.position, &body.items).await?))
}

async fn update_category(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<AisleBody>) -> AppResult<Json<store::Category>> {
    Ok(Json(store::update_category(&app.db, id, body.name.as_deref(), body.shift).await?))
}

async fn delete_category(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<store::Deleted>> {
    Ok(Json(store::delete_category(&app.db, id).await?))
}

async fn delete_aisle(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<store::Deleted>> {
    Ok(Json(store::delete_aisle(&app.db, id).await?))
}

async fn baseline(State(app): State<App>) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "marked": store::baseline(&app.db).await? })))
}

async fn delete_entry(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    store::delete_entry(&app.db, id, &who(&headers)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn item_names(State(app): State<App>) -> AppResult<Json<Vec<String>>> {
    Ok(Json(store::item_names(&app.db).await?))
}

async fn pantry(State(app): State<App>) -> AppResult<Json<Vec<store::Staple>>> {
    Ok(Json(store::pantry(&app.db).await?))
}

async fn keep(State(app): State<App>, Json(body): Json<AddBody>) -> AppResult<Json<store::Staple>> {
    Ok(Json(store::keep(&app.db, clean(&body.item)?).await?))
}

async fn set_stock(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<StockReq>) -> AppResult<Json<Value>> {
    let who = who(&headers);
    let state = match body.state {
        StockBody::Unknown => Stock::Unknown,
        StockBody::Stocked => Stock::Stocked,
        StockBody::Low => Stock::Low,
        StockBody::Out => Stock::Out,
        StockBody::Bought | StockBody::Have => {
            let how = if matches!(body.state, StockBody::Bought) { store::Restock::Bought } else { store::Restock::Have };
            store::restock(&app.db, id, how, Source::Pantry, &who).await?;
            return Ok(Json(json!({ "ok": true })));
        }
    };
    store::set_stock(&app.db, id, state, &default_list(&app).await?, &who).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn stats(State(app): State<App>) -> AppResult<Json<Vec<store::ItemStats>>> {
    Ok(Json(store::stats(&app.db).await?))
}

async fn rhythm(State(app): State<App>) -> AppResult<Json<store::Rhythm>> {
    Ok(Json(store::rhythm(&app.db).await?))
}

async fn events(State(app): State<App>, hide: Option<Extension<keys::HideWho>>, Query(q): Query<EventsQuery>) -> AppResult<Json<Vec<store::Event>>> {
    let mut events = store::events(&app.db, q.limit.unwrap_or(200).clamp(1, 5000)).await?;
    if hide.is_some() {
        events.iter_mut().for_each(|e| e.who.clear());
    }
    Ok(Json(events))
}

async fn sets(State(app): State<App>) -> AppResult<Json<Vec<store::Set>>> {
    Ok(Json(store::sets(&app.db).await?))
}

async fn save_set(State(app): State<App>, Json(body): Json<SetBody>) -> AppResult<Json<store::Set>> {
    Ok(Json(store::save_set(&app.db, &body.name, &body.items).await?))
}

async fn delete_set(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    store::delete_set(&app.db, id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn shopping(State(app): State<App>) -> AppResult<Json<Vec<store::Shopper>>> {
    Ok(Json(store::shopping(&app.db).await?))
}

async fn done_shopping(State(app): State<App>, headers: HeaderMap) -> AppResult<Json<Value>> {
    store::done_shopping(&app.db, &who(&headers)).await?;
    Ok(Json(json!({ "ok": true })))
}

/// A full copy as JSON, downloaded from the app.
async fn export(State(app): State<App>) -> AppResult<impl IntoResponse> {
    Ok((
        [(header::CONTENT_TYPE, "application/json"), (header::CONTENT_DISPOSITION, "attachment; filename=\"kitchen-export.json\"")],
        store::export(&app.db).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeBody {
    request_id: String,
    action: store::Action,
    item: Option<String>,
    item_id: Option<Uuid>,
    list: Option<String>,
    quantity: Option<i32>,
    #[serde(default)]
    create: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LookQuery {
    item: Option<String>,
    item_id: Option<Uuid>,
}

/// A request id: 8-100 letters, digits and `-_.:` (a UUID is fine).
fn request_id(raw: &str) -> AppResult<&str> {
    let ok = (8..=100).contains(&raw.len()) && raw.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c));
    if ok {
        Ok(raw)
    } else {
        Err(AppError::Invalid("requestId must be 8-100 letters, digits or -_.:"))
    }
}

/// For other programs (Kern's assistant): "we're out of / low on / have / bought X",
/// once per request id. Needs the API key when one is set. See `store::apply_change`.
async fn inventory_change(State(app): State<App>, headers: HeaderMap, Json(raw): Json<Value>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let body: ChangeBody = serde_json::from_value(raw.clone())
        .map_err(|_| AppError::Invalid("body must be {requestId, action: out|low|have|bought, item or itemId, list?, quantity?, create?}"))?;
    let id = request_id(&body.request_id)?;
    // Exactly one of item / itemId, checked before anything is claimed or looked up.
    match (&body.item, &body.item_id) {
        (Some(_), Some(_)) => return Err(AppError::BadRequest("send item or itemId, not both")),
        (None, None) => return Err(AppError::BadRequest("item or itemId is required")),
        _ => {}
    }
    let item = body.item.as_deref().map(clean).transpose()?;
    if body.create && body.item.is_none() {
        return Err(AppError::BadRequest("create needs item (a name), not itemId"));
    }
    if body.action != store::Action::Out && (body.list.is_some() || body.quantity.is_some() || body.create) {
        return Err(AppError::Invalid("list, quantity and create only go with out"));
    }
    let named = match body.list.as_deref() {
        Some(name) => {
            let found = named_list(&app, Some(name)).await?;
            if found.is_none() && !voice::ANY_LIST.contains(&names::key(name).as_str()) {
                return Err(AppError::Invalid("no such store"));
            }
            found
        }
        None => None,
    };
    let fallback = default_list(&app).await?;
    let who = who(&headers);
    let change = store::Change {
        request_id: id,
        request: &raw,
        action: body.action,
        item_id: body.item_id,
        item,
        list: named.as_ref(),
        default_list: &fallback,
        quantity: body.quantity,
        create: body.create,
        who: &who,
    };
    Ok(Json(store::apply_change(&app.db, change).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UndoAddBody {
    request_id: String,
    /// The request id of the add to take back.
    of: String,
}

/// For other programs (Kern's Undo): take back one add they made, by its request id, only if nothing has touched the
/// line since. See `store::undo_add_request`.
async fn inventory_undo(State(app): State<App>, headers: HeaderMap, Json(raw): Json<Value>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let body: UndoAddBody = serde_json::from_value(raw.clone()).map_err(|_| AppError::Invalid("body must be {requestId, of}"))?;
    let (id, of) = (request_id(&body.request_id)?, request_id(&body.of)?);
    Ok(Json(store::undo_add_request(&app.db, id, &raw, of).await?))
}

/// For other programs: where one item stands, by `item` (name) or `itemId`. Changes nothing.
async fn inventory_look(State(app): State<App>, headers: HeaderMap, Query(q): Query<LookQuery>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let item = q.item.as_deref().map(clean).transpose()?;
    Ok(Json(store::look_up(&app.db, q.item_id, item).await?))
}

// ---------------------------------------------------------------------------
// Recipes, tonight's pick and "what can we make", undo, and the Kern tab's settings.
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecipeBody {
    name: String,
    #[serde(default)]
    ingredients: Vec<String>,
    #[serde(default)]
    steps: Vec<String>,
    #[serde(default)]
    serves: String,
    #[serde(default)]
    source_url: String,
    /// Left out (a phone that doesn't know about it yet): kept as it was. null: cleared.
    #[serde(default, deserialize_with = "said")]
    minutes: Option<Option<i32>>,
}

/// Tells null from not there at all.
fn said<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<i32>>, D::Error> {
    Option::<i32>::deserialize(d).map(Some)
}

impl RecipeBody {
    fn input(&self) -> store::RecipeInput<'_> {
        store::RecipeInput {
            name: &self.name,
            ingredients: &self.ingredients,
            steps: &self.steps,
            serves: &self.serves,
            source_url: &self.source_url,
            minutes: self.minutes,
        }
    }
}

async fn recipe_view(app: &App, id: Uuid) -> AppResult<recipes::RecipeView> {
    let catalog = store::catalog(&app.db).await?;
    Ok(recipes::view(&store::recipe(&app.db, id).await?, &catalog))
}

/// Every recipe, A to Z, each line matched to the Pantry.
async fn recipe_list(State(app): State<App>) -> AppResult<Json<Vec<recipes::RecipeView>>> {
    let catalog = store::catalog(&app.db).await?;
    Ok(Json(store::recipes(&app.db).await?.iter().map(|r| recipes::view(r, &catalog)).collect()))
}

async fn recipe_get(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<recipes::RecipeView>> {
    Ok(Json(recipe_view(&app, id).await?))
}

async fn recipe_create(State(app): State<App>, Json(body): Json<RecipeBody>) -> AppResult<Json<recipes::RecipeView>> {
    let id = store::save_recipe(&app.db, None, body.input()).await?;
    Ok(Json(recipe_view(&app, id).await?))
}

async fn recipe_update(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<RecipeBody>) -> AppResult<Json<recipes::RecipeView>> {
    store::save_recipe(&app.db, Some(id), body.input()).await?;
    Ok(Json(recipe_view(&app, id).await?))
}

async fn recipe_delete(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    store::delete_recipe(&app.db, id).await?;
    Ok(Json(json!({ "ok": true })))
}

/// The made-up example recipes, added only when asked for.
async fn recipe_examples(State(app): State<App>) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "added": store::add_examples(&app.db).await? })))
}

#[derive(Deserialize)]
struct ImportBody {
    url: String,
}

/// Read a recipe page (its schema.org JSON-LD) into a draft. Nothing is saved:
/// the phone shows it, and saving is a separate POST /recipes.
async fn recipe_import(Json(body): Json<ImportBody>) -> AppResult<Json<recipes::Draft>> {
    let url = recipes::check_url(&body.url)?;
    let page = recipes::fetch_page(url.as_str()).await?;
    recipes::draft_from_html(&page, url.as_str()).map(Json).ok_or(AppError::Invalid("no recipe found on that page"))
}

#[derive(Deserialize)]
struct DayQuery {
    day: Option<String>,
}

/// The phone's own date ("2026-12-15"), else today in UTC.
fn day_of(raw: Option<&str>) -> AppResult<chrono::NaiveDate> {
    match raw {
        Some(d) => chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").map_err(|_| AppError::Invalid("day must be YYYY-MM-DD")),
        None => Ok(chrono::Utc::now().date_naive()),
    }
}

/// Every recipe ranked for Tonight, voice and Kern: the deterministic order of `recipes::rank`,
/// with one tie-breaker from the buying rhythm (`replenish::shaky`): between recipes level on
/// everything else, the one leaning on fewer Haves that are overdue by their rhythm comes first.
async fn ranked_recipes(app: &App, catalog: &recipes::Catalog) -> AppResult<Vec<recipes::RecipeView>> {
    let shaky = replenish::shaky(&store::stats(&app.db).await?);
    Ok(recipes::rank_with(store::recipes(&app.db).await?.iter().map(|r| recipes::view(r, catalog)).collect(), &shaky))
}

/// Tonight's pick (if any) and "what can we make": every recipe, best first,
/// from what the Pantry says. No model: see `recipes::rank`.
async fn tonight_for(app: &App, day: chrono::NaiveDate) -> AppResult<Value> {
    let catalog = store::catalog(&app.db).await?;
    let ranked = ranked_recipes(app, &catalog).await?;
    let pick = store::tonight(&app.db, day).await?;
    let picked = pick.and_then(|id| ranked.iter().find(|r| r.id == id).cloned());
    Ok(json!({ "day": day, "pick": picked, "canMake": ranked }))
}

async fn tonight_view(State(app): State<App>, Query(q): Query<DayQuery>) -> AppResult<Json<Value>> {
    Ok(Json(tonight_for(&app, day_of(q.day.as_deref())?).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PickBody {
    day: Option<String>,
    recipe_id: Uuid,
}

async fn tonight_pick(State(app): State<App>, headers: HeaderMap, Json(body): Json<PickBody>) -> AppResult<Json<Value>> {
    let day = day_of(body.day.as_deref())?;
    store::pick_tonight(&app.db, day, body.recipe_id, &who(&headers)).await?;
    Ok(Json(tonight_for(&app, day).await?))
}

async fn tonight_clear(State(app): State<App>, Query(q): Query<DayQuery>) -> AppResult<Json<Value>> {
    let day = day_of(q.day.as_deref())?;
    store::clear_tonight(&app.db, day).await?;
    Ok(Json(tonight_for(&app, day).await?))
}

/// "Undo that" (voice, Kern, a Shortcut): the last thing put on a list in the
/// last 10 minutes comes back off. No model, no name needed.
async fn undo_last_add(State(app): State<App>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let undone = store::undo_last_add(&app.db, &who(&headers)).await?;
    let speech = voice::undone_many(&undone);
    // "undone" stays the newest one (what callers already read); "all" has every line taken back.
    let all: Vec<Value> = undone.iter().map(|(name, list)| json!({ "name": name, "list": list })).collect();
    Ok(Json(json!({ "undone": all.first(), "all": all, "speech": speech })))
}

#[derive(Deserialize)]
struct MakeableQuery {
    hint: Option<String>,
    limit: Option<usize>,
}

/// For other programs (Kern's `kitchen_what_can_we_make`): the same deterministic
/// ranking as Tonight (`recipes::rank`), best first, in a compact shape. A hint
/// keeps recipes whose name or lines contain it; when none do, the full ranking
/// comes back with `hintMatched: false`. Changes nothing.
async fn makeable(State(app): State<App>, headers: HeaderMap, Query(q): Query<MakeableQuery>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let catalog = store::catalog(&app.db).await?;
    let ranked = ranked_recipes(&app, &catalog).await?;
    let limit = q.limit.unwrap_or(5).clamp(1, 20);
    let hint = q.hint.as_deref().map(str::trim).filter(|h| !h.is_empty());
    if hint.is_some_and(|h| h.chars().count() > 60 || h.chars().any(char::is_control)) {
        return Err(AppError::Invalid("hint must be at most 60 characters"));
    }
    Ok(Json(recipes::makeable(&ranked, hint, limit)))
}

/// Voice: "what can we make tonight?" Changes nothing.
async fn voice_tonight(State(app): State<App>) -> AppResult<Json<Value>> {
    let catalog = store::catalog(&app.db).await?;
    let ranked = ranked_recipes(&app, &catalog).await?;
    Ok(Json(json!({ "speech": voice::can_make(&ranked) })))
}

/// Where the Kern tab should send chat (the CSP allows only this origin).
async fn kern_config(State(app): State<App>) -> Json<Value> {
    // `tz`: the household's time zone (KB_TZ), so the phone words a receipt's day the way the server read it.
    Json(json!({ "origin": app.cfg.kern_origin, "tz": app.cfg.tz }))
}
