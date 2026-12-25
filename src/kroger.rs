//! Kroger's public API (Fred Meyer is a Kroger banner): the household's store, real aisle
//! locations, which product each item means there, its price and promo, and sending the
//! list to the household's Kroger cart. It only ever adds to the cart: checking out and
//! paying stay with the person, in Kroger's own app.
//!
//! Off unless the app's keys are set (`KROGER_CLIENT_ID` and `KROGER_CLIENT_SECRET`, read
//! from `secrets/kroger.env`, mounted at /run/secrets): then every /api/v1/kroger route
//! but the status says 404, and the phone app shows nothing of it.
//!
//! Products and searches are kept in Postgres. Prices and stock are shown for a day,
//! aisles for a week, so the daily limits (Products 10,000 calls) are never near: one
//! look at a list costs at most one batched product call and a few searches.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Form, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::{names, store, voice, App};

pub const API_BASE: &str = "https://api.kroger.com";
/// Product pictures are fetched (by this server, for the phone) only from here.
pub const IMAGE_PREFIX: &str = "https://www.kroger.com/product/images/";
/// Where the keys are read from, if the environment doesn't have them.
pub const SECRETS_FILE: &str = "/run/secrets/kroger.env";
/// Price, promo and stock are shown this long after Kroger said them.
const PRICE_HOURS: i64 = 24;
/// Aisles (and a search's results) this long, if Kroger can't be reached to refresh them.
const AISLE_DAYS: i64 = 7;
/// New searches one look at a list may make (the rest wait for the next look).
const SEARCHES_PER_LOOK: usize = 8;
/// "Any brand" picks the cheapest of this many top search results (further down, a search
/// for "milk" drifts to chocolate and creamer).
const ANY_BRAND_TOP: usize = 10;
/// Product and location calls a day, kept under Kroger's 10,000 for Products.
const DAILY_CALLS: u32 = 8000;
/// The connect step's state is good for this long, once.
const STATE_MINUTES: i32 = 10;
const STATE_COOKIE: &str = "kb_kroger_state";
/// Scopes asked of the household at connect: adding to its cart, nothing else.
const USER_SCOPE: &str = "cart.basic:write";

/// The app's Kroger keys and where to reach Kroger. No Debug: it holds the secret.
#[derive(Clone)]
pub struct Settings {
    pub client_id: String,
    pub client_secret: String,
    /// `https://api.kroger.com` (a test server in tests).
    pub api_base: String,
    /// Registered with the app in Kroger's developer portal; Kroger sends the person back here.
    pub redirect_uri: String,
}

impl Settings {
    /// From the environment, else from `file` (KEY=VALUE lines). None, and Kroger stays off,
    /// unless both keys are there and the addresses are real URLs.
    pub fn load(file: &str) -> Option<Settings> {
        let from_file: HashMap<String, String> = std::fs::read_to_string(file).map(|t| parse_env(&t)).unwrap_or_default();
        let var = |k: &str| std::env::var(k).ok().or_else(|| from_file.get(k).cloned()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let s = Settings {
            client_id: var("KROGER_CLIENT_ID")?,
            client_secret: var("KROGER_CLIENT_SECRET")?,
            api_base: var("KROGER_API_BASE").unwrap_or_else(|| API_BASE.into()).trim_end_matches('/').to_string(),
            redirect_uri: var("KROGER_REDIRECT_URI").unwrap_or_else(|| "http://localhost:8600/kroger/callback".into()),
        };
        let ok = reqwest::Url::parse(&s.api_base).is_ok() && reqwest::Url::parse(&s.redirect_uri).is_ok();
        ok.then_some(s)
    }
}

/// `KEY=VALUE` lines (an optional `export `, quotes around the value, # comments).
pub fn parse_env(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let (k, v) = l.strip_prefix("export ").unwrap_or(l).split_once('=')?;
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(v);
            Some((k.trim().to_string(), v.to_string()))
        })
        .collect()
}

/// Why a call to Kroger didn't work.
#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// Kroger said no (a 4xx other than 401/429), with its status.
    Refused(u16),
    /// Rate limited, or holding off after errors.
    Busy,
    /// Kroger couldn't be reached, or it failed (5xx).
    Down,
    /// The household's Kroger account isn't connected, or the connection was revoked.
    NotConnected,
    /// `invalid_grant`: the sign-in code or refresh token itself is no good (used, expired or
    /// revoked). Every other refusal of a token request says nothing about it.
    BadGrant,
}

impl From<Fail> for AppError {
    fn from(f: Fail) -> Self {
        match f {
            Fail::Busy => AppError::Upstream("Kroger is busy; try again in a few minutes"),
            Fail::NotConnected => AppError::Conflict("connect the Kroger account first"),
            Fail::Refused(_) | Fail::BadGrant | Fail::Down => AppError::Upstream("couldn't reach Kroger"),
        }
    }
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

/// Use a token until a minute before Kroger says it ends (30 minutes, usually).
fn lasts(secs: Option<u64>) -> Duration {
    Duration::from_secs(secs.unwrap_or(1800).saturating_sub(60).max(30))
}

/// How long Kroger asked us to wait (Retry-After or ratelimit-reset), 1 minute to 1 hour; else 10 minutes.
fn wait_from(headers: &HeaderMap) -> Duration {
    let secs = ["retry-after", "ratelimit-reset"].iter().find_map(|h| headers.get(*h).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()));
    Duration::from_secs(secs.unwrap_or(600).clamp(60, 3600))
}

/// One Kroger client for the whole server: cached tokens, a back-off and a daily budget.
pub struct Kroger {
    s: Settings,
    http: reqwest::Client,
    app_token: Mutex<Option<(String, Instant)>>,
    /// Held while refreshing: Kroger replaces the refresh token on every use.
    user_token: tokio::sync::Mutex<Option<(String, Instant)>>,
    quiet_until: Mutex<Option<Instant>>,
    calls: Mutex<(chrono::NaiveDate, u32)>,
    /// Held for a whole "send to cart": two phones (or a phone and the voice command) pressing
    /// it together take turns, so the second sees what the first already sent.
    send_turn: tokio::sync::Mutex<()>,
}

impl Kroger {
    pub fn new(s: Settings) -> Kroger {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build().expect("http client");
        Kroger {
            s,
            http,
            app_token: Mutex::new(None),
            user_token: tokio::sync::Mutex::new(None),
            quiet_until: Mutex::new(None),
            calls: Mutex::new((Utc::now().date_naive(), 0)),
            send_turn: tokio::sync::Mutex::new(()),
        }
    }

    fn hold_off(&self, wait: Duration) {
        *self.quiet_until.lock().unwrap() = Some(Instant::now() + wait);
    }

    fn holding_off(&self) -> bool {
        self.quiet_until.lock().unwrap().is_some_and(|t| Instant::now() < t)
    }

    /// One more call today, unless the day's budget is spent.
    fn spend(&self) -> bool {
        let today = Utc::now().date_naive();
        let mut calls = self.calls.lock().unwrap();
        if calls.0 != today {
            *calls = (today, 0);
        }
        if calls.1 >= DAILY_CALLS {
            return false;
        }
        calls.1 += 1;
        true
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<TokenReply, Fail> {
        let res = self
            .http
            .post(format!("{}/v1/connect/oauth2/token", self.s.api_base))
            .basic_auth(&self.s.client_id, Some(&self.s.client_secret))
            .form(form)
            .send()
            .await
            .map_err(|_| Fail::Down)?;
        let status = res.status();
        if status.is_server_error() {
            return Err(Fail::Down);
        }
        if !status.is_success() {
            let said: Value = res.bytes().await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
            if said["error"] == "invalid_grant" {
                return Err(Fail::BadGrant);
            }
            eprintln!("kroger: a token request was refused ({}), and not because of the token", status.as_u16());
            return Err(Fail::Refused(status.as_u16()));
        }
        let bytes = res.bytes().await.map_err(|_| Fail::Down)?;
        serde_json::from_slice(&bytes).map_err(|_| Fail::Down)
    }

    /// The app's own token (client credentials, product.compact), for products and locations.
    async fn app_token(&self) -> Result<String, Fail> {
        let cached = self.app_token.lock().unwrap().clone();
        if let Some((token, until)) = cached {
            if Instant::now() < until {
                return Ok(token);
            }
        }
        let reply = self.token(&[("grant_type", "client_credentials"), ("scope", "product.compact")]).await?;
        *self.app_token.lock().unwrap() = Some((reply.access_token.clone(), Instant::now() + lasts(reply.expires_in)));
        Ok(reply.access_token)
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, Fail> {
        for attempt in 0..2 {
            if self.holding_off() || !self.spend() {
                return Err(Fail::Busy);
            }
            let token = self.app_token().await?;
            let sent =
                self.http.get(format!("{}{path}", self.s.api_base)).bearer_auth(&token).header(header::ACCEPT, "application/json").query(query).send().await;
            let res = match sent {
                Ok(res) => res,
                Err(_) => {
                    self.hold_off(Duration::from_secs(60));
                    return Err(Fail::Down);
                }
            };
            match res.status().as_u16() {
                200..=299 => {
                    let bytes = res.bytes().await.map_err(|_| Fail::Down)?;
                    return serde_json::from_slice(&bytes).map_err(|_| Fail::Down);
                }
                401 if attempt == 0 => {
                    *self.app_token.lock().unwrap() = None; // expired early: one more try with a new one
                }
                429 => {
                    self.hold_off(wait_from(res.headers()));
                    return Err(Fail::Busy);
                }
                s if s >= 500 => {
                    self.hold_off(Duration::from_secs(60));
                    return Err(Fail::Down);
                }
                s => return Err(Fail::Refused(s)),
            }
        }
        Err(Fail::Down)
    }

    /// What's under `data` in Kroger's answer. An empty list is an answer; a 200 with no list,
    /// or with none of its entries readable, is not (it would be kept as "no results" for a
    /// day), so it counts as Kroger being down and is left alone for a minute.
    fn listed<T>(&self, v: &Value, one: fn(&Value) -> Option<T>) -> Result<Vec<T>, Fail> {
        let read = v["data"].as_array().map(|a| (a.len(), a.iter().filter_map(one).collect::<Vec<T>>()));
        match read {
            Some((sent, found)) if sent == 0 || !found.is_empty() => Ok(found),
            _ => {
                self.hold_off(Duration::from_secs(60));
                Err(Fail::Down)
            }
        }
    }

    /// Stores near a ZIP code, nearest first.
    pub async fn locations(&self, zip: &str) -> Result<Vec<Location>, Fail> {
        let v = self.get("/v1/locations", &[("filter.zipCode.near", zip.into()), ("filter.limit", "20".into())]).await?;
        self.listed(&v, location_from)
    }

    pub async fn location(&self, id: &str) -> Result<Location, Fail> {
        let v = self.get(&format!("/v1/locations/{id}"), &[]).await?;
        location_from(&v["data"]).ok_or(Fail::Refused(404))
    }

    pub async fn search(&self, term: &str, location: &str) -> Result<Vec<Product>, Fail> {
        let query = [("filter.term", term.into()), ("filter.locationId", location.into()), ("filter.limit", "20".into())];
        self.listed(&self.get("/v1/products", &query).await?, product_from)
    }

    pub async fn by_ids(&self, ids: &[String], location: &str) -> Result<Vec<Product>, Fail> {
        let mut out = Vec::new();
        for chunk in ids.chunks(50) {
            let query = [("filter.productId", chunk.join(",")), ("filter.locationId", location.into()), ("filter.limit", "50".into())];
            out.extend(self.listed(&self.get("/v1/products", &query).await?, product_from)?);
        }
        Ok(out)
    }

    /// Where the connect step sends the person: Kroger's sign-in, asking to add to their cart.
    pub fn authorize_url(&self, state: &str) -> String {
        let mut url = reqwest::Url::parse(&format!("{}/v1/connect/oauth2/authorize", self.s.api_base)).expect("checked at startup");
        url.query_pairs_mut()
            .append_pair("scope", USER_SCOPE)
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.s.client_id)
            .append_pair("redirect_uri", &self.s.redirect_uri)
            .append_pair("state", state);
        url.to_string()
    }

    /// The code Kroger sent back becomes the household's connection.
    pub async fn connect(&self, db: &PgPool, code: &str) -> Result<(), Fail> {
        let reply = self.token(&[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &self.s.redirect_uri)]).await?;
        let refresh = reply.refresh_token.as_deref().ok_or(Fail::Refused(400))?;
        sqlx::query(
            "INSERT INTO kroger_account (id, refresh_token) VALUES (TRUE, $1)
             ON CONFLICT (id) DO UPDATE SET refresh_token = $1, connected_at = now(), refreshed_at = now()",
        )
        .bind(refresh)
        .execute(db)
        .await
        .map_err(|_| Fail::Down)?;
        *self.user_token.lock().await = Some((reply.access_token, Instant::now() + lasts(reply.expires_in)));
        Ok(())
    }

    pub async fn disconnect(&self, db: &PgPool) -> AppResult<()> {
        let mut held = self.user_token.lock().await;
        sqlx::query("DELETE FROM kroger_account").execute(db).await?;
        *held = None;
        Ok(())
    }

    /// The household's token, refreshed when needed (`fresh` forces it).
    async fn user_token(&self, db: &PgPool, fresh: bool) -> Result<String, Fail> {
        let mut held = self.user_token.lock().await;
        if let (false, Some((token, until))) = (fresh, (*held).as_ref()) {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let refresh: Option<String> = sqlx::query_scalar("SELECT refresh_token FROM kroger_account").fetch_optional(db).await.map_err(|_| Fail::Down)?;
        let refresh = refresh.ok_or(Fail::NotConnected)?;
        match self.token(&[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).await {
            Ok(reply) => {
                if let Some(next) = reply.refresh_token.as_deref() {
                    sqlx::query("UPDATE kroger_account SET refresh_token = $1, refreshed_at = now()").bind(next).execute(db).await.map_err(|_| Fail::Down)?;
                }
                *held = Some((reply.access_token.clone(), Instant::now() + lasts(reply.expires_in)));
                Ok(reply.access_token)
            }
            Err(Fail::BadGrant) => {
                // Revoked or expired (six months): it has to be connected again. Only then: a
                // refusal of our keys or of the request leaves a token that still works.
                sqlx::query("DELETE FROM kroger_account").execute(db).await.map_err(|_| Fail::Down)?;
                *held = None;
                Err(Fail::NotConnected)
            }
            Err(e) => Err(e),
        }
    }

    /// PUT /v1/cart/add. Only adds; nothing here can check out or pay.
    async fn cart_add(&self, db: &PgPool, items: &[(String, i32)]) -> Result<(), Fail> {
        let body = json!({ "items": items.iter().map(|(upc, quantity)| json!({ "upc": upc, "quantity": quantity })).collect::<Vec<_>>() });
        for attempt in 0..2 {
            let token = self.user_token(db, attempt > 0).await?;
            let res = self
                .http
                .put(format!("{}/v1/cart/add", self.s.api_base))
                .bearer_auth(&token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.to_string())
                .send()
                .await
                .map_err(|_| Fail::Down)?;
            match res.status().as_u16() {
                200..=299 => return Ok(()),
                401 if attempt == 0 => continue,
                401 | 403 => return Err(Fail::NotConnected),
                429 => return Err(Fail::Busy),
                s if s >= 500 => return Err(Fail::Down),
                s => return Err(Fail::Refused(s)),
            }
        }
        Err(Fail::NotConnected)
    }

    /// The scheme://host[:port] the redirect URI is on: the connect step only works there.
    pub fn connect_origin(&self) -> String {
        reqwest::Url::parse(&self.s.redirect_uri).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
    }

    fn api_origin(&self) -> String {
        reqwest::Url::parse(&self.s.api_base).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// What Kroger says, compacted.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub location_id: String,
    pub chain: String,
    pub name: String,
    pub address: String,
}

fn text(v: &Value, at: &str) -> String {
    match v.pointer(at) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

pub fn location_from(v: &Value) -> Option<Location> {
    let id = text(v, "/locationId");
    if id.is_empty() {
        return None;
    }
    let region = format!("{} {}", text(v, "/address/state"), text(v, "/address/zipCode")).trim().to_string();
    let address = [text(v, "/address/addressLine1"), text(v, "/address/city"), region].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
    Some(Location { location_id: id, chain: text(v, "/chain"), name: text(v, "/name"), address })
}

/// Where a product sits in the store (the first of Kroger's aisleLocations).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Spot {
    /// "Aisle 12", "Produce".
    pub description: String,
    /// "12" (Kroger's aisle number), or empty.
    pub number: String,
    pub side: String,
    pub bay: String,
    pub shelf: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub product_id: String,
    pub upc: String,
    pub brand: String,
    pub description: String,
    pub size: String,
    /// Kroger's picture (the phone gets it through /kroger/img/{productId}).
    pub image: Option<String>,
    /// Regular price at the store, in cents.
    pub price: Option<i64>,
    /// Sale price, in cents, when lower than the regular one.
    pub promo: Option<i64>,
    /// HIGH, LOW or TEMPORARILY_OUT_OF_STOCK.
    pub stock: Option<String>,
    pub aisle: Option<Spot>,
}

fn image_from(v: &Value) -> Option<String> {
    let images = v.get("images")?.as_array()?;
    let pick = images.iter().find(|i| i["perspective"] == "front").or_else(|| images.iter().find(|i| i["featured"] == true)).or(images.first())?;
    let sizes = pick.get("sizes")?.as_array()?;
    ["medium", "small", "thumbnail", "large"]
        .iter()
        .find_map(|want| sizes.iter().find(|z| z["size"] == *want))
        .or(sizes.first())
        .and_then(|z| z["url"].as_str())
        .filter(|u| u.starts_with(IMAGE_PREFIX))
        .map(str::to_string)
}

/// One product from Kroger's Products API, with the store's aisle, price and stock when
/// the request named a store.
pub fn product_from(v: &Value) -> Option<Product> {
    let id = text(v, "/productId");
    if id.is_empty() {
        return None;
    }
    let item = v.pointer("/items/0").cloned().unwrap_or(Value::Null);
    let cents = |at: &str| item.pointer(at).and_then(Value::as_f64).filter(|d| *d > 0.0).map(|d| (d * 100.0).round() as i64);
    let price = cents("/price/regular");
    let promo = cents("/price/promo").filter(|p| price.is_none_or(|regular| *p < regular));
    let stock = Some(text(&item, "/inventory/stockLevel")).filter(|s| !s.is_empty());
    let aisle = v
        .get("aisleLocations")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .map(|a| Spot {
            description: text(a, "/description"),
            number: text(a, "/number"),
            side: text(a, "/side"),
            bay: text(a, "/bayNumber"),
            shelf: text(a, "/shelfNumber"),
        })
        .filter(|a| !a.description.is_empty() || !a.number.is_empty());
    let upc = Some(text(v, "/upc")).filter(|u| !u.is_empty()).unwrap_or_else(|| id.clone());
    Some(Product {
        product_id: id,
        upc,
        brand: text(v, "/brand"),
        description: text(v, "/description"),
        size: text(&item, "/size"),
        image: image_from(v),
        price,
        promo,
        stock,
        aisle,
    })
}

/// What can still be shown of something Kroger said `age` ago: prices and stock for a day,
/// the aisle for a week, the name and size always.
pub fn as_seen(mut p: Product, age: chrono::Duration) -> Product {
    if age > chrono::Duration::hours(PRICE_HOURS) {
        p.price = None;
        p.promo = None;
        p.stock = None;
    }
    if age > chrono::Duration::days(AISLE_DAYS) {
        p.aisle = None;
    }
    p
}

// ---------------------------------------------------------------------------
// The database side: settings, picks and the caches.
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow, Default)]
struct StoreRow {
    location_id: Option<String>,
    name: String,
    address: String,
    list_id: Option<Uuid>,
}

async fn store_row(db: &PgPool) -> AppResult<StoreRow> {
    Ok(sqlx::query_as("SELECT location_id, name, address, list_id FROM kroger_store").fetch_optional(db).await?.unwrap_or_default())
}

async fn connected(db: &PgPool) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM kroger_account)").fetch_one(db).await?)
}

async fn keep_products(db: &PgPool, location: &str, products: &[Product]) -> AppResult<()> {
    for p in products {
        sqlx::query(
            "INSERT INTO kroger_products (location_id, product_id, data, fetched_at) VALUES ($1, $2, $3::jsonb, now())
             ON CONFLICT (location_id, product_id) DO UPDATE SET data = excluded.data, fetched_at = now()",
        )
        .bind(location)
        .bind(&p.product_id)
        .bind(serde_json::to_string(p).unwrap_or_default())
        .execute(db)
        .await?;
    }
    crate::products::seen_at_kroger(db, products).await;
    Ok(())
}

/// What's kept for these products at this store (`None` location: any store, newest).
async fn cached(db: &PgPool, location: Option<&str>, ids: &[String]) -> AppResult<HashMap<String, (Product, DateTime<Utc>)>> {
    let rows: Vec<(String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT DISTINCT ON (product_id) product_id, data::text, fetched_at FROM kroger_products
         WHERE product_id = ANY($1) AND ($2::text IS NULL OR location_id = $2)
         ORDER BY product_id, fetched_at DESC",
    )
    .bind(ids)
    .bind(location)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().filter_map(|(id, data, at)| serde_json::from_str(&data).ok().map(|p| (id, (p, at)))).collect())
}

/// These products at the store, refreshing (one batched call) any older than a day.
pub(crate) async fn products_for(k: &Kroger, db: &PgPool, location: &str, ids: &[String]) -> AppResult<HashMap<String, Product>> {
    let now = Utc::now();
    let ids: Vec<String> = ids.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
    let mut have = cached(db, Some(location), &ids).await?;
    let stale: Vec<String> = ids.iter().filter(|id| have.get(*id).is_none_or(|(_, at)| now - *at > chrono::Duration::hours(PRICE_HOURS))).cloned().collect();
    if !stale.is_empty() {
        if let Ok(fresh) = k.by_ids(&stale, location).await {
            keep_products(db, location, &fresh).await?;
            for p in fresh {
                have.insert(p.product_id.clone(), (p, now));
            }
        }
    }
    Ok(have.into_iter().map(|(id, (p, at))| (id, as_seen(p, now - at))).collect())
}

/// A search term as kept: lowercase, single spaces. Kroger takes 3-127 characters.
fn term_of(raw: &str) -> Option<String> {
    let term = names::key(raw);
    (3..=127).contains(&term.chars().count()).then_some(term)
}

/// What searching `term` at the store turns up, best first: kept a day, searched again
/// (while `budget` lasts) after that, and an older answer used for up to a week if
/// Kroger can't be reached.
pub(crate) async fn search_ids(k: &Kroger, db: &PgPool, location: &str, term: &str, budget: &mut usize) -> AppResult<Option<Vec<String>>> {
    let row: Option<(Vec<String>, DateTime<Utc>)> = sqlx::query_as("SELECT product_ids, fetched_at FROM kroger_searches WHERE location_id = $1 AND term = $2")
        .bind(location)
        .bind(term)
        .fetch_optional(db)
        .await?;
    let age = |at: &DateTime<Utc>| Utc::now() - *at;
    if let Some((ids, at)) = &row {
        if age(at) <= chrono::Duration::hours(PRICE_HOURS) {
            return Ok(Some(ids.clone()));
        }
    }
    let fallback = row.filter(|(_, at)| age(at) <= chrono::Duration::days(AISLE_DAYS)).map(|(ids, _)| ids);
    if *budget == 0 {
        return Ok(fallback);
    }
    *budget -= 1;
    match k.search(term, location).await {
        Ok(found) => {
            keep_products(db, location, &found).await?;
            let ids: Vec<String> = found.iter().map(|p| p.product_id.clone()).collect();
            sqlx::query(
                "INSERT INTO kroger_searches (location_id, term, product_ids, fetched_at) VALUES ($1, $2, $3, now())
                 ON CONFLICT (location_id, term) DO UPDATE SET product_ids = $3, fetched_at = now()",
            )
            .bind(location)
            .bind(term)
            .bind(&ids)
            .execute(db)
            .await?;
            Ok(Some(ids))
        }
        Err(_) => Ok(fallback),
    }
}

/// What the household said an item means at the store.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    /// This one product.
    Product(String),
    /// Any brand: the cheapest today of what searching these words turns up.
    AnyBrand(String),
}

async fn choices(db: &PgPool, items: &[Uuid]) -> AppResult<HashMap<Uuid, Choice>> {
    let rows: Vec<(Uuid, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT item_id, product_id, any_term FROM kroger_choices WHERE item_id = ANY($1)").bind(items).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(item, product, term)| match (product, term) {
            (Some(p), _) => Some((item, Choice::Product(p))),
            (None, Some(t)) => Some((item, Choice::AnyBrand(t))),
            (None, None) => None,
        })
        .collect())
}

/// A package size to compare by: "1/2 Gallon" and "1/2 gal" alike, "32 onz" and "32 oz".
fn size_key(size: &str) -> String {
    let s = size.to_lowercase().replace("gallon", "gal").replace("ounces", "oz").replace("ounce", "oz").replace("onz", "oz");
    s.chars().filter(|c| c.is_alphanumeric() || *c == '/' || *c == '.').collect()
}

/// "Any brand" never lands on a product the household excludes (`diet`): with exclusions set,
/// only the ids whose known contents pass `diet::check` (and unverified ones only when the
/// household allows them) are left for `cheapest`. With no exclusions the ids are unchanged.
pub(crate) async fn diet_allowed(db: &PgPool, diet: &crate::diet::Diet, ids: &[String], products: &HashMap<String, Product>) -> sqlx::Result<Vec<String>> {
    if diet.exclude.is_empty() {
        return Ok(ids.to_vec());
    }
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(p) = products.get(id) else { continue };
        let rows = match crate::products::kroger_upc13(&p.upc) {
            Ok(g) => crate::enrich::rows(db, &g).await?,
            Err(_) => Vec::new(),
        };
        let known = crate::diet::Known::from_rows(&rows, &[&p.description, &p.brand]);
        if crate::diet::offered(diet, &crate::diet::check(diet, &known)) {
            out.push(id.clone());
        }
    }
    Ok(out)
}

/// "Any brand": Kroger's top result for the search (`ids`, best first) sets the size, and
/// the item is the cheapest product in that size among the top results that the store has
/// today, sale prices counting; on a tie the better-ranked one. (Cheapest of all would
/// nearly always be the smallest package: 14.5 oz broth instead of 32, 12 eggs instead of
/// 18.) None of that size in stock: the best-ranked one in stock; all out: the top one.
pub fn cheapest<'a>(ids: &[String], products: &'a HashMap<String, Product>) -> Option<&'a Product> {
    let top: Vec<&Product> = ids.iter().take(ANY_BRAND_TOP).filter_map(|id| products.get(id)).collect();
    let first = *top.first()?;
    let size = size_key(&first.size);
    let in_stock = |p: &&Product| p.stock.as_deref() != Some("TEMPORARILY_OUT_OF_STOCK");
    let same_size = top.iter().copied().filter(|p| if size.is_empty() { p.product_id == first.product_id } else { size_key(&p.size) == size });
    same_size
        .filter(in_stock)
        .filter_map(|p| p.promo.or(p.price).map(|cents| (cents, p)))
        .min_by_key(|(cents, _)| *cents)
        .map(|(_, p)| p)
        .or_else(|| top.iter().copied().find(in_stock))
        .or(Some(first))
}

/// What each open line means at the store: the household's pick, or by default "any brand"
/// of the item's name (`true`: the default, nothing picked). Too short a name to search
/// (under 3 letters) and nothing picked: left out.
fn with_defaults(lines: &[Line], picked: &HashMap<Uuid, Choice>) -> Vec<(Uuid, Choice, bool)> {
    let mut seen = HashSet::new();
    let mut out: Vec<(Uuid, Choice, bool)> = lines
        .iter()
        .filter(|l| seen.insert(l.item_id))
        .filter_map(|l| match picked.get(&l.item_id) {
            Some(c) => Some((l.item_id, c.clone(), false)),
            None => term_of(&l.name).map(|t| (l.item_id, Choice::AnyBrand(t), true)),
        })
        .collect();
    // Picks first, so they get the searches when a look can't make them all.
    out.sort_by_key(|(_, _, auto)| *auto);
    out
}

/// The top search results for each "any brand" line (searching while `budget` lasts).
async fn any_brand_ids(k: &Kroger, db: &PgPool, location: &str, meant: &[(Uuid, Choice, bool)], budget: &mut usize) -> AppResult<HashMap<Uuid, Vec<String>>> {
    let mut out = HashMap::new();
    for (item, choice, _) in meant {
        let Choice::AnyBrand(term) = choice else { continue };
        if let Some(ids) = search_ids(k, db, location, term, budget).await? {
            out.insert(*item, ids.into_iter().take(ANY_BRAND_TOP).collect());
        }
    }
    Ok(out)
}

/// One open line at the Kroger store's list: its own unbought lines and the ones from other
/// stores' lists that sell there too (what the list shows, and what voice reads out).
struct Line {
    entry_id: Uuid,
    item_id: Uuid,
    name: String,
    quantity: i32,
}

async fn open_lines(db: &PgPool, list_id: Uuid) -> AppResult<(String, Vec<Line>)> {
    let detail = store::list(db, list_id).await?;
    let mut seen = HashSet::new();
    let lines = detail
        .items
        .into_iter()
        .filter(|e| !e.checked)
        .chain(detail.also_here)
        .filter(|e| seen.insert(e.item_id))
        .map(|e| Line { entry_id: e.id, item_id: e.item_id, name: e.name, quantity: e.quantity })
        .collect();
    Ok((detail.name, lines))
}

// ---------------------------------------------------------------------------
// Routes.
// ---------------------------------------------------------------------------

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/kroger", get(status))
        .route("/api/v1/kroger/locations", get(locations))
        .route("/api/v1/kroger/store", put(set_store))
        .route("/api/v1/kroger/items", get(items))
        .route("/api/v1/kroger/search", get(search))
        .route("/api/v1/kroger/choices/{item}", put(choose).delete(forget))
        .route("/api/v1/kroger/account", delete(disconnect))
        .route("/api/v1/kroger/cart", post(|app: State<App>, body: axum::body::Bytes| to_the_end(cart(app, body))))
        .route("/api/v1/voice/kroger-cart", post(|app: State<App>| to_the_end(voice_cart(app))))
        .route("/kroger/connect", get(connect_page).post(connect_start))
        .route("/kroger/callback", get(callback))
        .route("/kroger/img/{id}", get(image))
}

/// The client, or 404 while Kroger is off.
fn on(app: &App) -> AppResult<&Kroger> {
    app.kroger.as_deref().ok_or(AppError::NotFound("kroger is not set up"))
}

/// Whether Kroger is on, the store, which list shops there, and whether the account is connected.
async fn status(State(app): State<App>) -> AppResult<Json<Value>> {
    let Some(k) = app.kroger.as_deref() else {
        return Ok(Json(json!({ "enabled": false })));
    };
    let st = store_row(&app.db).await?;
    let store = st.location_id.as_ref().map(|id| json!({ "locationId": id, "name": st.name, "address": st.address }));
    Ok(Json(json!({
        "enabled": true,
        "store": store,
        "listId": st.list_id,
        "connected": connected(&app.db).await?,
        "connectUrl": format!("{}/kroger/connect", k.connect_origin()),
    })))
}

#[derive(Deserialize)]
struct ZipQuery {
    zip: String,
}

/// Stores near a ZIP code, for picking the household's.
async fn locations(State(app): State<App>, Query(q): Query<ZipQuery>) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    let zip = q.zip.trim();
    if zip.len() != 5 || !zip.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Invalid("zip must be 5 digits"));
    }
    Ok(Json(json!({ "locations": k.locations(zip).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoreBody {
    location_id: Option<String>,
    list_id: Option<Uuid>,
}

fn location_id(raw: &str) -> AppResult<&str> {
    let id = raw.trim();
    let ok = id.len() == 8 && id.chars().all(|c| c.is_ascii_alphanumeric());
    if ok {
        Ok(id)
    } else {
        Err(AppError::Invalid("locationId must be Kroger's 8-character store id"))
    }
}

/// Pick the store (checked with Kroger) and/or the list that shops there.
async fn set_store(State(app): State<App>, Json(body): Json<StoreBody>) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    if let Some(raw) = body.location_id.as_deref() {
        let found = match k.location(location_id(raw)?).await {
            Err(Fail::Refused(400 | 404)) => return Err(AppError::NotFound("Kroger doesn't know that store")),
            other => other?,
        };
        sqlx::query(
            "INSERT INTO kroger_store (id, location_id, name, address) VALUES (TRUE, $1, $2, $3)
             ON CONFLICT (id) DO UPDATE SET location_id = $1, name = $2, address = $3, updated_at = now()",
        )
        .bind(&found.location_id)
        .bind(&found.name)
        .bind(&found.address)
        .execute(&app.db)
        .await?;
    }
    if let Some(list) = body.list_id {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM lists WHERE id = $1)").bind(list).fetch_one(&app.db).await?;
        if !exists {
            return Err(AppError::NotFound("no such list"));
        }
        sqlx::query("INSERT INTO kroger_store (id, list_id) VALUES (TRUE, $1) ON CONFLICT (id) DO UPDATE SET list_id = $1, updated_at = now()")
            .bind(list)
            .execute(&app.db)
            .await?;
    }
    status(State(app)).await
}

/// For each item open at the Kroger store's list: its product with aisle, price, promo and
/// stock. That's the one picked, or for "any brand" today's cheapest in the top result's
/// size (`anyBrand`: the search words). Items with nothing picked are "any brand" of their
/// name by default (`auto: true`).
async fn items(State(app): State<App>) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    let st = store_row(&app.db).await?;
    let (Some(location), Some(list_id)) = (st.location_id, st.list_id) else {
        return Ok(Json(json!({ "listId": st.list_id, "items": {} })));
    };
    let (_, lines) = open_lines(&app.db, list_id).await?;
    let picked = choices(&app.db, &lines.iter().map(|l| l.item_id).collect::<Vec<_>>()).await?;
    let meant = with_defaults(&lines, &picked);
    let mut budget = SEARCHES_PER_LOOK;
    let any = any_brand_ids(k, &app.db, &location, &meant, &mut budget).await?;
    let exact = meant.iter().filter_map(|(_, c, _)| match c {
        Choice::Product(id) => Some(id.clone()),
        Choice::AnyBrand(_) => None,
    });
    let ids: Vec<String> = exact.chain(any.values().flatten().cloned()).collect();
    let products = products_for(k, &app.db, &location, &ids).await?;
    let diet = crate::diet::load(&app.db).await?;
    let mut allowed: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (item, ids) in &any {
        allowed.insert(*item, diet_allowed(&app.db, &diet, ids, &products).await?);
    }
    let mut out = serde_json::Map::new();
    for (item, choice, auto) in &meant {
        let seen = match choice {
            Choice::Product(id) => products.get(id).map(|p| json!({ "product": p, "chosen": true })),
            Choice::AnyBrand(term) => {
                allowed.get(item).and_then(|ids| cheapest(ids, &products)).map(|p| json!({ "product": p, "chosen": true, "anyBrand": term, "auto": auto }))
            }
        };
        if let Some(seen) = seen {
            out.insert(item.to_string(), seen);
        }
    }
    Ok(Json(json!({ "listId": list_id, "items": out })))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

/// The picker: products for a few words at the household's store, best first.
async fn search(State(app): State<App>, Query(q): Query<SearchQuery>) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    let location = store_row(&app.db).await?.location_id.ok_or(AppError::Invalid("pick the Kroger store first"))?;
    let term = term_of(&q.q).ok_or(AppError::Invalid("search for 3-127 characters"))?;
    let mut budget = 1;
    let Some(ids) = search_ids(k, &app.db, &location, &term, &mut budget).await? else {
        return Err(AppError::Upstream("couldn't reach Kroger"));
    };
    let found = products_for(k, &app.db, &location, &ids).await?;
    let products: Vec<&Product> = ids.iter().filter_map(|id| found.get(id)).collect();
    Ok(Json(json!({ "products": products })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChoiceBody {
    product_id: Option<String>,
    /// Any brand: the search words whose cheapest result the item means, day by day.
    any_brand: Option<String>,
}

/// Remember what an item means at the store: one product (which must have come from a
/// search), or `anyBrand` with search words (the cheapest of their top results, each time).
async fn choose(State(app): State<App>, headers: HeaderMap, Path(item): Path<Uuid>, Json(body): Json<ChoiceBody>) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    let item_known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE id = $1)").bind(item).fetch_one(&app.db).await?;
    if !item_known {
        return Err(AppError::NotFound("no such item"));
    }
    let (product_id, any_term, reply) = match (body.product_id.as_deref().map(str::trim), body.any_brand.as_deref()) {
        (Some(product), None) => {
            let found = cached(&app.db, None, &[product.to_string()]).await?;
            let Some((p, at)) = found.into_values().next() else {
                return Err(AppError::NotFound("search for that product first"));
            };
            let reply = json!({ "product": as_seen(p.clone(), Utc::now() - at), "chosen": true });
            (Some(p.product_id), None, reply)
        }
        (None, Some(words)) => {
            let term = term_of(words).ok_or(AppError::Invalid("search for 3-127 characters"))?;
            let location = store_row(&app.db).await?.location_id.ok_or(AppError::Invalid("pick the Kroger store first"))?;
            let mut budget = 1;
            let ids: Vec<String> = search_ids(k, &app.db, &location, &term, &mut budget)
                .await?
                .ok_or(AppError::Upstream("couldn't reach Kroger"))?
                .into_iter()
                .take(ANY_BRAND_TOP)
                .collect();
            let products = products_for(k, &app.db, &location, &ids).await?;
            let diet = crate::diet::load(&app.db).await?;
            let ids = diet_allowed(&app.db, &diet, &ids, &products).await?;
            let p = cheapest(&ids, &products).ok_or(AppError::NotFound("nothing found for that"))?;
            let reply = json!({ "product": p, "chosen": true, "anyBrand": term });
            (None, Some(term), reply)
        }
        _ => return Err(AppError::Invalid("send productId or anyBrand")),
    };
    sqlx::query(
        "INSERT INTO kroger_choices (item_id, product_id, any_term, chosen_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (item_id) DO UPDATE SET product_id = $2, any_term = $3, chosen_by = $4, chosen_at = now()",
    )
    .bind(item)
    .bind(product_id)
    .bind(any_term)
    .bind(crate::who(&headers))
    .execute(&app.db)
    .await?;
    Ok(Json(reply))
}

async fn forget(State(app): State<App>, Path(item): Path<Uuid>) -> AppResult<Json<Value>> {
    on(&app)?;
    sqlx::query("DELETE FROM kroger_choices WHERE item_id = $1").bind(item).execute(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn disconnect(State(app): State<App>) -> AppResult<Json<Value>> {
    on(&app)?.disconnect(&app.db).await?;
    Ok(Json(json!({ "ok": true })))
}

/// What sending the list to the cart did.
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CartReport {
    pub list: String,
    /// Went in now.
    pub sent: Vec<String>,
    /// Sent before with the same product and quantity (skipped unless `again`).
    pub already: Vec<String>,
    /// No product: nothing picked and nothing found searching its name.
    pub need_pick: Vec<String>,
}

/// Why nothing could be sent.
pub enum Stop {
    NoList,
    NotConnected,
    Trouble(Fail),
}

/// Send the open lines at the Kroger store's list to the household's Kroger cart: those
/// with a product (picked, or for "any brand", the default, the cheapest at this moment), at the line's
/// quantity. Lines already sent with the same product and quantity are skipped unless
/// `again`. Never checks out.
async fn send_to_cart(app: &App, k: &Kroger, again: bool) -> AppResult<Result<CartReport, Stop>> {
    let _turn = k.send_turn.lock().await;
    send_to_cart_locked(app, k, again).await
}

/// `send_to_cart` for a caller that already holds `k.send_turn`.
async fn send_to_cart_locked(app: &App, k: &Kroger, again: bool) -> AppResult<Result<CartReport, Stop>> {
    let Some(list_id) = store_row(&app.db).await?.list_id else {
        return Ok(Err(Stop::NoList));
    };
    if !connected(&app.db).await? {
        return Ok(Err(Stop::NotConnected));
    }
    let (list, lines) = open_lines(&app.db, list_id).await?;
    let picked = choices(&app.db, &lines.iter().map(|l| l.item_id).collect::<Vec<_>>()).await?;
    let meant = with_defaults(&lines, &picked);
    let exact: Vec<String> = meant
        .iter()
        .filter_map(|(_, c, _)| match c {
            Choice::Product(id) => Some(id.clone()),
            Choice::AnyBrand(_) => None,
        })
        .collect();
    let products = cached(&app.db, None, &exact).await?;
    // "Any brand" (picked, or the default) is settled now, at today's prices (one batched
    // refresh if they're stale).
    let mut cheapest_now: HashMap<Uuid, String> = HashMap::new();
    if let Some(location) = store_row(&app.db).await?.location_id {
        let mut budget = SEARCHES_PER_LOOK;
        let any = any_brand_ids(k, &app.db, &location, &meant, &mut budget).await?;
        let fresh = products_for(k, &app.db, &location, &any.values().flatten().cloned().collect::<Vec<_>>()).await?;
        let diet = crate::diet::load(&app.db).await?;
        for (item, ids) in &any {
            let ids = diet_allowed(&app.db, &diet, ids, &fresh).await?;
            if let Some(p) = cheapest(&ids, &fresh) {
                cheapest_now.insert(*item, p.upc.clone());
            }
        }
    }
    let meant: HashMap<Uuid, Choice> = meant.into_iter().map(|(item, c, _)| (item, c)).collect();
    let sent_before: HashMap<Uuid, (String, i32)> =
        sqlx::query_as::<_, (Uuid, String, i32)>("SELECT entry_id, upc, quantity FROM kroger_cart_sends WHERE entry_id = ANY($1)")
            .bind(lines.iter().map(|l| l.entry_id).collect::<Vec<_>>())
            .fetch_all(&app.db)
            .await?
            .into_iter()
            .map(|(e, u, q)| (e, (u, q)))
            .collect();
    let mut report = CartReport { list, ..Default::default() };
    let mut going: Vec<(&Line, String)> = Vec::new();
    for line in &lines {
        // Nothing found for an "any brand" line (or too short a name to search): it needs a pick.
        let upc = match meant.get(&line.item_id) {
            Some(Choice::Product(id)) => products.get(id).map(|(p, _)| p.upc.clone()),
            Some(Choice::AnyBrand(_)) => cheapest_now.get(&line.item_id).cloned(),
            None => None,
        };
        match upc {
            None => report.need_pick.push(line.name.clone()),
            Some(upc) if !again && sent_before.get(&line.entry_id) == Some(&(upc.clone(), line.quantity)) => report.already.push(line.name.clone()),
            Some(upc) => going.push((line, upc)),
        }
    }
    if going.is_empty() {
        return Ok(Ok(report));
    }
    let items: Vec<(String, i32)> = going.iter().map(|(l, upc)| (upc.clone(), l.quantity)).collect();
    match k.cart_add(&app.db, &items).await {
        Ok(()) => {}
        Err(Fail::NotConnected) => return Ok(Err(Stop::NotConnected)),
        Err(e) => return Ok(Err(Stop::Trouble(e))),
    }
    for (line, upc) in &going {
        sqlx::query(
            "INSERT INTO kroger_cart_sends (entry_id, upc, quantity) VALUES ($1, $2, $3)
             ON CONFLICT (entry_id) DO UPDATE SET upc = $2, quantity = $3, sent_at = now()",
        )
        .bind(line.entry_id)
        .bind(upc)
        .bind(line.quantity)
        .execute(&app.db)
        .await?;
        report.sent.push(line.name.clone());
    }
    Ok(Ok(report))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CartBody {
    #[serde(default)]
    again: bool,
    /// Chosen by the caller for this press (8-100 letters, digits or -_.:): sending the same id again returns the first
    /// answer and adds nothing (a retry, or a second tap), like /inventory.
    request_id: Option<String>,
}

/// The app's "Send to cart".
async fn cart(State(app): State<App>, body: axum::body::Bytes) -> AppResult<Json<Value>> {
    let k = on(&app)?;
    let body = if body.iter().all(u8::is_ascii_whitespace) {
        CartBody::default()
    } else {
        serde_json::from_slice::<CartBody>(&body).map_err(|_| AppError::Invalid("body must be {again?: bool, requestId?: string}"))?
    };
    // Take our turn first: the same id in flight waits here for the first to finish. The claim below is its own
    // short transaction, so no database connection is held while Kroger is slow.
    let _turn = k.send_turn.lock().await;
    let mut claim = None;
    if let Some(id) = body.request_id.as_deref() {
        // The same rule as /inventory's ids (one namespace in `applied_requests`).
        if !(8..=100).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)) {
            return Err(AppError::Invalid("requestId must be 8-100 letters, digits or -_.:"));
        }
        if let Some(first) = store::claim_for_send(&app.db, id, &json!({ "cart": true, "again": body.again })).await? {
            return Ok(Json(first));
        }
        claim = Some(id);
    }
    let sent = send_to_cart_locked(&app, k, body.again).await;
    // A failed send is not remembered (the claim is released), so the same id can be retried.
    if !matches!(sent, Ok(Ok(_))) {
        if let Some(id) = claim {
            store::release_request(&app.db, id).await;
        }
    }
    match sent? {
        Ok(report) => {
            let mut reply = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));
            reply["replayed"] = json!(false);
            if let Some(id) = claim {
                reply["requestId"] = json!(id);
                // The lines are already marked sent, so if this write is lost a retry skips them.
                store::finish_request(&app.db, id, reply.clone()).await?;
            }
            Ok(Json(reply))
        }
        Err(Stop::NoList) => Err(AppError::Invalid("pick which list shops at Kroger first")),
        Err(Stop::NotConnected) => Err(Fail::NotConnected.into()),
        Err(Stop::Trouble(e)) => Err(e.into()),
    }
}

/// A send runs as its own task: a phone that hangs up (it gives up after 20 s) must not stop it between Kroger's answer
/// and writing down what was sent, or the retry puts the same groceries in the cart again.
async fn to_the_end<T: Send + 'static>(work: impl std::future::Future<Output = AppResult<T>> + Send + 'static) -> AppResult<T> {
    tokio::spawn(work).await.unwrap_or(Err(AppError::Conflict("the send did not finish: look at the cart in Kroger's app before trying again")))
}

/// Voice: "send the Fred Meyer list to my cart". The owner asks for it by name, so no
/// confirmation; the reply says how many went in and how many still need a product.
async fn voice_cart(State(app): State<App>) -> AppResult<Json<Value>> {
    let Some(k) = app.kroger.as_deref() else {
        return Ok(Json(json!({ "speech": voice::kroger_cart(voice::CartSaid::Off) })));
    };
    let said = match send_to_cart(&app, k, false).await? {
        Ok(r) => {
            let speech = voice::kroger_cart(voice::CartSaid::Done { list: &r.list, sent: r.sent.len(), already: r.already.len(), pick: r.need_pick.len() });
            let mut reply = serde_json::to_value(&r).unwrap_or_else(|_| json!({}));
            reply["speech"] = json!(speech);
            return Ok(Json(reply));
        }
        Err(Stop::NoList) => voice::CartSaid::NoList,
        Err(Stop::NotConnected) => voice::CartSaid::NotConnected,
        Err(Stop::Trouble(_)) => voice::CartSaid::Trouble,
    };
    Ok(Json(json!({ "speech": voice::kroger_cart(said) })))
}

// ---------------------------------------------------------------------------
// Connecting the household's Kroger account (once, from a browser).
// ---------------------------------------------------------------------------

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// A plain page (no scripts, no styles). `body` is already escaped HTML.
fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{t}</title></head><body><h1>{t}</h1>{body}</body></html>",
        t = escape(title)
    );
    (status, [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], html).into_response()
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

/// The connect page. Kroger only sends the person back to the registered redirect URI,
/// so it has to be opened on that address (for now http://localhost:8600 through an SSH
/// tunnel to the G9; once Kitchen Brain has its own domain, there).
async fn connect_page(State(app): State<App>, headers: HeaderMap) -> Response {
    let Some(k) = app.kroger.as_deref() else {
        return page(StatusCode::NOT_FOUND, "Kroger isn't set up", "<p>Kitchen Brain doesn't have the Kroger keys yet.</p>");
    };
    let origin = k.connect_origin();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let here = reqwest::Url::parse(&origin).ok().map(|u| match u.port() {
        Some(p) => format!("{}:{p}", u.host_str().unwrap_or("")),
        None => u.host_str().unwrap_or("").to_string(),
    });
    if here.as_deref() != Some(host) {
        let url = escape(&format!("{origin}/kroger/connect"));
        return page(
            StatusCode::OK,
            "Connect from your PC",
            &format!(
                "<p>Kroger only sends you back to {o}, so open <a href=\"{url}\">{url}</a> on your PC (with the SSH tunnel to the G9 open).</p>",
                o = escape(&origin)
            ),
        );
    }
    let connected = connected(&app.db).await.unwrap_or(false);
    let key =
        if app.cfg.api_key.is_some() { "<p><label>Household key <input type=\"password\" name=\"key\" autocomplete=\"off\" required></label></p>" } else { "" };
    let said = if connected { "<p>Your Kroger account is connected. Connect again to switch accounts.</p>" } else { "" };
    let mut res = page(
        StatusCode::OK,
        "Connect Kroger",
        &format!(
            "{said}<p>Kitchen Brain will only add things to your Kroger cart. You check out and pay in the Fred Meyer app yourself.</p>\
             <form method=\"post\" action=\"/kroger/connect\">{key}<p><button type=\"submit\">Connect Kroger</button></p></form>"
        ),
    );
    // The form posts here, then goes on to Kroger's sign-in: allow that one origin.
    let csp = crate::content_security_policy(app.cfg.kern_origin.as_deref()).replace("form-action 'self'", &format!("form-action 'self' {}", k.api_origin()));
    if let Ok(v) = HeaderValue::from_str(&csp) {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
    }
    res
}

#[derive(Deserialize)]
struct ConnectForm {
    key: Option<String>,
}

/// Start the connect step: a one-use state (also in a cookie) and off to Kroger's sign-in.
async fn connect_start(State(app): State<App>, Form(form): Form<ConnectForm>) -> Response {
    let Some(k) = app.kroger.as_deref() else {
        return page(StatusCode::NOT_FOUND, "Kroger isn't set up", "<p>Kitchen Brain doesn't have the Kroger keys yet.</p>");
    };
    if let Some(expected) = &app.cfg.api_key {
        if !crate::same_key(form.key.unwrap_or_default().trim().as_bytes(), expected.as_bytes()) {
            return page(StatusCode::UNAUTHORIZED, "Wrong key", "<p>That's not the household key. <a href=\"/kroger/connect\">Try again</a>.</p>");
        }
    }
    let state = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let saved = async {
        sqlx::query("DELETE FROM kroger_oauth_states WHERE created_at < now() - make_interval(mins => $1)").bind(STATE_MINUTES).execute(&app.db).await?;
        sqlx::query("INSERT INTO kroger_oauth_states (state) VALUES ($1)").bind(&state).execute(&app.db).await
    };
    if saved.await.is_err() {
        return page(StatusCode::SERVICE_UNAVAILABLE, "Try again", "<p>The database didn't answer.</p>");
    }
    let mut res = (StatusCode::SEE_OTHER, [(header::LOCATION, k.authorize_url(&state))]).into_response();
    let jar = format!("{STATE_COOKIE}={state}; Path=/kroger; Max-Age={}; HttpOnly; SameSite=Lax", STATE_MINUTES * 60);
    if let Ok(v) = HeaderValue::from_str(&jar) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Where Kroger sends the person back. The state must be the one this browser was given
/// (cookie) and one this server made in the last ten minutes, used once.
async fn callback(State(app): State<App>, headers: HeaderMap, Query(q): Query<CallbackQuery>) -> Response {
    let Some(k) = app.kroger.as_deref() else {
        return page(StatusCode::NOT_FOUND, "Kroger isn't set up", "<p>Kitchen Brain doesn't have the Kroger keys yet.</p>");
    };
    let again = "<p><a href=\"/kroger/connect\">Try again</a>.</p>";
    let state = q.state.unwrap_or_default();
    let ours = !state.is_empty() && cookie(&headers, STATE_COOKIE).as_deref() == Some(state.as_str());
    let fresh: bool = ours
        && sqlx::query("DELETE FROM kroger_oauth_states WHERE state = $1 AND created_at > now() - make_interval(mins => $2)")
            .bind(&state)
            .bind(STATE_MINUTES)
            .execute(&app.db)
            .await
            .map(|r| r.rows_affected() == 1)
            .unwrap_or(false);
    let mut res = if !fresh {
        page(StatusCode::BAD_REQUEST, "Not connected", &format!("<p>That sign-in didn't start here, or it took over ten minutes.</p>{again}"))
    } else if q.error.is_some() {
        page(StatusCode::OK, "Not connected", &format!("<p>Kroger didn't connect it (maybe you said no).</p>{again}"))
    } else {
        match q.code.as_deref().map(str::trim).filter(|c| !c.is_empty() && c.len() <= 2048) {
            None => page(StatusCode::BAD_REQUEST, "Not connected", &format!("<p>Kroger didn't send a code.</p>{again}")),
            Some(code) => match k.connect(&app.db, code).await {
                Ok(()) => page(
                    StatusCode::OK,
                    "Kroger's connected",
                    "<p>Send the list to your cart from the app, or say \"send the Fred Meyer list to my cart\". You can close this tab.</p>",
                ),
                Err(_) => page(StatusCode::BAD_GATEWAY, "Not connected", &format!("<p>Kroger didn't take the code.</p>{again}")),
            },
        }
    };
    let gone = format!("{STATE_COOKIE}=; Path=/kroger; Max-Age=0; HttpOnly; SameSite=Lax");
    if let Ok(v) = HeaderValue::from_str(&gone) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

/// A product's picture, fetched from Kroger's image host for the phone (whose pages may
/// only load images from this server). Only pictures of products Kroger listed for us.
async fn image(State(app): State<App>, Path(id): Path<String>) -> Response {
    let missing = || StatusCode::NOT_FOUND.into_response();
    let Some(k) = app.kroger.as_deref() else { return missing() };
    if id.is_empty() || id.len() > 20 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return missing();
    }
    let Ok(found) = cached(&app.db, None, &[id]).await else { return missing() };
    let Some(url) = found.into_values().next().and_then(|(p, _)| p.image).filter(|u| u.starts_with(IMAGE_PREFIX)) else {
        return missing();
    };
    let Ok(res) = k.http.get(&url).send().await else { return StatusCode::BAD_GATEWAY.into_response() };
    let kind = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if !res.status().is_success() || !matches!(kind.as_str(), "image/jpeg" | "image/png" | "image/webp" | "image/gif") {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if res.content_length().is_some_and(|n| n > 2_000_000) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let Ok(bytes) = res.bytes().await else { return StatusCode::BAD_GATEWAY.into_response() };
    if bytes.len() > 2_000_000 {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "public, max-age=604800".to_string())], bytes).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_product_with_its_aisle_price_and_stock() {
        let v = json!({
            "productId": "0001111041700", "upc": "0001111041700", "brand": "Kroger", "description": "Kroger 2% Milk",
            "images": [{ "perspective": "back", "sizes": [] }, { "perspective": "front", "sizes": [
                { "size": "large", "url": "https://www.kroger.com/product/images/large/front/0001111041700" },
                { "size": "medium", "url": "https://www.kroger.com/product/images/medium/front/0001111041700" } ] }],
            "items": [{ "size": "1 gal", "price": { "regular": 3.49, "promo": 2.99 }, "inventory": { "stockLevel": "LOW" } }],
            "aisleLocations": [{ "description": "Aisle 12", "number": "12", "side": "L", "bayNumber": "4", "shelfNumber": "2" }]
        });
        let p = product_from(&v).unwrap();
        assert_eq!((p.price, p.promo, p.stock.as_deref(), p.size.as_str()), (Some(349), Some(299), Some("LOW"), "1 gal"));
        assert_eq!(p.aisle.as_ref().map(|a| (a.description.as_str(), a.number.as_str(), a.bay.as_str())), Some(("Aisle 12", "12", "4")));
        assert_eq!(p.image.as_deref(), Some("https://www.kroger.com/product/images/medium/front/0001111041700"));
    }

    #[test]
    fn no_sale_no_promo_and_foreign_images_are_dropped() {
        let v = json!({ "productId": "1", "items": [{ "price": { "regular": 2.0, "promo": 0 } }],
            "images": [{ "perspective": "front", "sizes": [{ "size": "medium", "url": "https://evil.example/x.jpg" }] }] });
        let p = product_from(&v).unwrap();
        assert_eq!((p.price, p.promo, p.image, p.upc.as_str()), (Some(200), None, None, "1"));
        assert!(product_from(&json!({ "description": "no id" })).is_none());
    }

    #[test]
    fn old_prices_go_first_then_aisles() {
        let p = Product { price: Some(100), promo: Some(90), stock: Some("HIGH".into()), aisle: Some(Spot::default()), ..Default::default() };
        let day = as_seen(p.clone(), chrono::Duration::hours(30));
        assert_eq!((day.price, day.promo, day.stock.is_none(), day.aisle.is_some()), (None, None, true, true));
        assert!(as_seen(p.clone(), chrono::Duration::days(8)).aisle.is_none());
        assert_eq!(as_seen(p.clone(), chrono::Duration::hours(2)), p);
    }

    #[test]
    fn the_secrets_file_is_key_value_lines() {
        let got = parse_env("# kroger\nKROGER_CLIENT_ID=abc\nexport KROGER_CLIENT_SECRET=\"s=1\"\n\nJUNK\n");
        assert_eq!(got.get("KROGER_CLIENT_ID").map(String::as_str), Some("abc"));
        assert_eq!(got.get("KROGER_CLIENT_SECRET").map(String::as_str), Some("s=1"));
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn locations_read_as_one_line() {
        let v = json!({ "locationId": "70100123", "chain": "FRED MEYER", "name": "Fred Meyer - Columbia House",
            "address": { "addressLine1": "7411 NE 117th Ave", "city": "Vancouver", "state": "WA", "zipCode": "98662" } });
        assert_eq!(location_from(&v).unwrap().address, "7411 NE 117th Ave, Vancouver, WA 98662");
    }
}
