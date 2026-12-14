pub mod error;
pub mod names;
pub mod store;
pub mod voice;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post};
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
    /// If set, the voice endpoints require it in the X-API-Key header.
    pub api_key: Option<String>,
}

#[derive(Clone)]
struct App {
    db: PgPool,
    cfg: Arc<Config>,
}

#[derive(Deserialize)]
struct AddBody {
    #[serde(default)]
    item: String,
    list: Option<String>,
    quantity: Option<i32>,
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
    let web = ServeDir::new(&cfg.web_dir).append_index_html_on_directories(true);
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/lists", get(lists).post(create_list))
        .route("/api/v1/lists/{id}", get(list).patch(update_list).delete(delete_list))
        .route("/api/v1/categories", get(categories).post(create_category))
        .route("/api/v1/categories/{id}", patch(update_category).delete(delete_category))
        .route("/api/v1/lists/{id}/items", post(add_to_list))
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
        .fallback_service(web)
        .with_state(App { db, cfg: Arc::new(cfg) })
}

fn clean(item: &str) -> AppResult<&str> {
    let item = item.trim();
    if item.is_empty() || item.chars().count() > 120 {
        return Err(AppError::Invalid("item must be 1-120 characters"));
    }
    Ok(item)
}

async fn healthz(State(app): State<App>) -> AppResult<Json<Value>> {
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM items").fetch_one(&app.db).await?;
    Ok(Json(json!({ "status": "ok", "db": true, "items": items })))
}

/// The name the phone gave itself (X-Who, percent-encoded), or empty.
fn who(headers: &HeaderMap) -> String {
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

fn authorize(app: &App, headers: &HeaderMap) -> AppResult<()> {
    match &app.cfg.api_key {
        Some(expected) if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) => {
            Err(AppError::Unauthorized)
        }
        _ => Ok(()),
    }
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
    let named = named_list(&app, body.list.as_deref()).await?;
    let fallback = default_list(&app).await?;
    let added = store::add(&app.db, named.as_ref(), &fallback, clean(&body.item)?, body.quantity, Source::Voice, &who(&headers)).await?;
    let speech = voice::added(&added.item.name, &added.list, added.result == "already_on_list", added.known);
    let mut reply = serde_json::to_value(&added).unwrap_or_else(|_| json!({}));
    reply["speech"] = json!(speech);
    Ok(Json(reply))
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
    let open: Vec<String> = detail.items.into_iter().filter(|e| !e.checked).map(|e| e.name).collect();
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

async fn list(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<store::ListDetail>> {
    Ok(Json(store::list(&app.db, id).await?))
}

async fn add_to_list(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<AddBody>,
) -> AppResult<Json<store::Added>> {
    let detail = store::list(&app.db, id).await?;
    let target = store::ListSummary { id: detail.id, name: detail.name, main: false };
    Ok(Json(store::add(&app.db, Some(&target), &target, clean(&body.item)?, body.quantity, Source::App, &who(&headers)).await?))
}

async fn update_entry(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<EntryBody>,
) -> AppResult<Json<Value>> {
    if body.quantity.is_some() || body.note.is_some() || body.list_id.is_some() {
        store::update_entry(&app.db, id, body.quantity, body.note.as_deref(), body.list_id).await?;
    }
    if let Some(checked) = body.checked {
        store::set_checked(&app.db, id, checked, &who(&headers)).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn update_item(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<ItemBody>) -> AppResult<Json<Value>> {
    let patch = store::ItemPatch {
        name: body.name,
        aisle_id: body.aisle_id,
        staple: body.staple,
        usual_list_id: body.usual_list_id,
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

async fn set_stock(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<StockReq>,
) -> AppResult<Json<Value>> {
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

async fn events(State(app): State<App>, Query(q): Query<EventsQuery>) -> AppResult<Json<Vec<store::Event>>> {
    Ok(Json(store::events(&app.db, q.limit.unwrap_or(200).clamp(1, 5000)).await?))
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
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"kitchen-export.json\""),
        ],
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
    if ok { Ok(raw) } else { Err(AppError::Invalid("requestId must be 8-100 letters, digits or -_.:")) }
}

/// For other programs (Kern's assistant): "we're out of / low on / have / bought X",
/// once per request id. Needs the API key when one is set. See `store::apply_change`.
async fn inventory_change(State(app): State<App>, headers: HeaderMap, Json(raw): Json<Value>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let body: ChangeBody = serde_json::from_value(raw.clone()).map_err(|_| {
        AppError::Invalid("body must be {requestId, action: out|low|have|bought, item or itemId, list?, quantity?, create?}")
    })?;
    let id = request_id(&body.request_id)?;
    let item = body.item.as_deref().map(clean).transpose()?;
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

/// For other programs: where one item stands, by `item` (name) or `itemId`. Changes nothing.
async fn inventory_look(State(app): State<App>, headers: HeaderMap, Query(q): Query<LookQuery>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let item = q.item.as_deref().map(clean).transpose()?;
    Ok(Json(store::look_up(&app.db, q.item_id, item).await?))
}
