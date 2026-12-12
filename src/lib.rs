pub mod error;
pub mod names;
pub mod store;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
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
    /// If set, POST /api/v1/list/add requires it in the X-API-Key header.
    pub api_key: Option<String>,
}

#[derive(Clone)]
struct App {
    db: PgPool,
    cfg: Arc<Config>,
}

#[derive(Deserialize)]
struct AddBody {
    item: String,
    list: Option<String>,
}

#[derive(Deserialize)]
struct CheckBody {
    checked: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum StockBody {
    Stocked,
    Out,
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
        .route("/api/v1/list/add", post(voice_add))
        .route("/api/v1/lists", get(lists))
        .route("/api/v1/lists/{id}", get(list))
        .route("/api/v1/lists/{id}/items", post(add_to_list))
        .route("/api/v1/entries/{id}", patch(check_entry))
        .route("/api/v1/entries/{id}", delete(delete_entry))
        .route("/api/v1/items", get(item_names))
        .route("/api/v1/stock", get(pantry))
        .route("/api/v1/stock/{id}", post(set_stock))
        .route("/api/v1/stats", get(stats))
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

/// Voice / NFC / buttons: "I'm out of X", optionally naming a list.
async fn voice_add(State(app): State<App>, headers: HeaderMap, Json(body): Json<AddBody>) -> AppResult<Json<store::Added>> {
    if let Some(expected) = &app.cfg.api_key {
        let given = headers.get("x-api-key").and_then(|v| v.to_str().ok());
        if given != Some(expected.as_str()) {
            return Err(AppError::Unauthorized);
        }
    }
    let name = body.list.as_deref().unwrap_or(&app.cfg.default_list);
    let target = store::list_by_name(&app.db, name).await?;
    Ok(Json(store::add(&app.db, &target, clean(&body.item)?, Source::Voice).await?))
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
    Ok(Json(store::add(&app.db, &target, clean(&body.item)?, Source::App).await?))
}

async fn check_entry(State(app): State<App>, Path(id): Path<Uuid>, Json(body): Json<CheckBody>) -> AppResult<Json<Value>> {
    store::set_checked(&app.db, id, body.checked).await?;
    Ok(Json(json!({ "ok": true })))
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
        StockBody::Out => Stock::Out,
    };
    let default_list = store::list_by_name(&app.db, &app.cfg.default_list).await?;
    store::set_stock(&app.db, id, state, &default_list).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn stats(State(app): State<App>) -> AppResult<Json<Vec<store::ItemStats>>> {
    Ok(Json(store::stats(&app.db).await?))
}

async fn events(State(app): State<App>, Query(q): Query<EventsQuery>) -> AppResult<Json<Vec<store::Event>>> {
    Ok(Json(store::events(&app.db, q.limit.unwrap_or(200).clamp(1, 5000)).await?))
}
