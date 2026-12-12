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
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum StockBody {
    Stocked,
    Low,
    Out,
    Bought,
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
        .route("/api/v1/lists", get(lists))
        .route("/api/v1/lists/{id}", get(list))
        .route("/api/v1/lists/{id}/items", post(add_to_list))
        .route("/api/v1/voice/add", post(voice_add))
        .route("/api/v1/voice/have", post(voice_have))
        .route("/api/v1/voice/low", post(voice_low))
        .route("/api/v1/voice/remove", post(voice_remove))
        .route("/api/v1/voice/list", post(voice_list))
        .route("/api/v1/voice/sentences.yaml", get(voice_sentences))
        .route("/api/v1/aisles", get(aisles))
        .route("/api/v1/items/{id}", patch(update_item))
        .route("/api/v1/stock/baseline", post(baseline))
        .route("/api/v1/entries/{id}", patch(update_entry))
        .route("/api/v1/entries/{id}", delete(delete_entry))
        .route("/api/v1/items", get(item_names))
        .route("/api/v1/stock", get(pantry))
        .route("/api/v1/stock/{id}", post(set_stock))
        .route("/api/v1/stats", get(stats))
        .route("/api/v1/rhythm", get(rhythm))
        .route("/api/v1/events", get(events))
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

fn authorize(app: &App, headers: &HeaderMap) -> AppResult<()> {
    match &app.cfg.api_key {
        Some(expected) if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) => {
            Err(AppError::Unauthorized)
        }
        _ => Ok(()),
    }
}

/// The list a voice command named, if it named one.
async fn named_list(app: &App, name: Option<&str>) -> AppResult<Option<store::ListSummary>> {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => Ok(Some(store::list_by_name(&app.db, name).await?)),
        None => Ok(None),
    }
}

async fn default_list(app: &App) -> AppResult<store::ListSummary> {
    store::list_by_name(&app.db, &app.cfg.default_list).await
}

/// Voice / NFC / buttons: "I'm out of X", optionally naming a list.
/// The reply includes `speech`, the sentence to say back.
async fn voice_add(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let named = named_list(&app, body.list.as_deref()).await?;
    let fallback = default_list(&app).await?;
    let added = store::add(&app.db, named.as_ref(), &fallback, clean(&body.item)?, Source::Voice).await?;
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

/// Voice: "take X off the list".
async fn voice_remove(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<Value>> {
    authorize(&app, &headers)?;
    let asked = clean(&body.item)?;
    let found = store::remove_by_name(&app.db, asked).await?;
    let speech = voice::removed(found.as_ref().map(|(name, removed)| (name.as_str(), *removed)), asked);
    Ok(Json(json!({ "removed": found.is_some_and(|(_, removed)| removed), "speech": speech })))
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

/// Phrase file for the speech recognizer, rebuilt from the current catalog.
async fn voice_sentences(State(app): State<App>) -> AppResult<impl IntoResponse> {
    let names = store::item_names(&app.db).await?;
    Ok(([(header::CONTENT_TYPE, "text/yaml; charset=utf-8")], voice::sentences_yaml(&names)))
}

async fn lists(State(app): State<App>) -> AppResult<Json<Vec<store::ListSummary>>> {
    Ok(Json(store::lists(&app.db).await?))
}

async fn list(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<store::ListDetail>> {
    Ok(Json(store::list(&app.db, id).await?))
}

async fn add_to_list(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<AddBody>) -> AppResult<Json<store::Added>> {
    let detail = store::list(&app.db, id).await?;
    let target = store::ListSummary { id: detail.id, name: detail.name };
    Ok(Json(store::add(&app.db, Some(&target), &target, clean(&body.item)?, Source::App).await?))
}

async fn update_entry(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<EntryBody>) -> AppResult<Json<Value>> {
    if body.quantity.is_some() || body.note.is_some() || body.list_id.is_some() {
        store::update_entry(&app.db, id, body.quantity, body.note.as_deref(), body.list_id).await?;
    }
    if let Some(checked) = body.checked {
        store::set_checked(&app.db, id, checked).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn update_item(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<ItemBody>) -> AppResult<Json<Value>> {
    let patch = store::ItemPatch { name: body.name, aisle_id: body.aisle_id, staple: body.staple, usual_list_id: body.usual_list_id };
    store::update_item(&app.db, id, patch).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn aisles(State(app): State<App>) -> AppResult<Json<Vec<store::Aisle>>> {
    Ok(Json(store::aisles(&app.db).await?))
}

async fn baseline(State(app): State<App>) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "marked": store::baseline(&app.db).await? })))
}

async fn delete_entry(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    store::delete_entry(&app.db, id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn item_names(State(app): State<App>) -> AppResult<Json<Vec<String>>> {
    Ok(Json(store::item_names(&app.db).await?))
}

async fn pantry(State(app): State<App>) -> AppResult<Json<Vec<store::Staple>>> {
    Ok(Json(store::pantry(&app.db).await?))
}

async fn set_stock(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<StockReq>) -> AppResult<Json<Value>> {
    let state = match body.state {
        StockBody::Stocked => Stock::Stocked,
        StockBody::Low => Stock::Low,
        StockBody::Out => Stock::Out,
        StockBody::Bought => {
            store::bought(&app.db, id, Source::Pantry).await?;
            return Ok(Json(json!({ "ok": true })));
        }
    };
    store::set_stock(&app.db, id, state, &default_list(&app).await?).await?;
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
