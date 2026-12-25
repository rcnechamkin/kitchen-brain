//! Product identity (roadmap phase 1): one row per real product, keyed by its GTIN-14
//! (`products`), every retailer identifier kept raw as received (`product_ids`), and the
//! household's items mapped to the products they mean (`item_products`). Nobody scans:
//! the GTINs come from what Kitchen Brain is told anyway (Kroger products now; receipts,
//! Target and Open Food Facts later). Lists and the pantry keep working on items.
//!
//! One normalizer per source turns a raw identifier into a GTIN-14, or says why it can't
//! (`NoGtin`). They are pure and tested here. Like `kroger.rs`, this module keeps its own
//! SQL (an exception to "all SQL in store.rs").
//!
//! The Kroger rule (checked against Open Food Facts, roadmap V3): Kroger's 13-digit `upc`
//! is a `0` and the first 12 digits of the GTIN-13, with the check digit dropped. So the
//! GTIN-13 is `upc[1..]` plus the GS1 check digit of that, and the GTIN-14 a `0` before it.
//! Zero-padding the raw code instead would mis-key every Fred Meyer product.

use std::collections::BTreeMap;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::{kroger, App};

/// Where a raw identifier came from (`product_ids.source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// Kroger's 13-digit `upc` (check digit dropped).
    KrogerUpc13,
    /// Kroger's `productId` (the same 13-digit form, so far always equal to the upc).
    KrogerProductId,
    /// A Costco item number: Costco's own, never a GTIN until a person confirms a match.
    CostcoItem,
    /// Target's TCIN: Target's own id (its UPC comes from Target separately).
    TargetTcin,
    /// Target's DPCI (department-class-item, `123-45-6789`): Target's own id.
    TargetDpci,
    /// A code printed on or exported with a receipt line.
    ReceiptCode,
    /// An Open Food Facts product code.
    Off,
}

impl Source {
    pub const ALL: [Source; 7] =
        [Source::KrogerUpc13, Source::KrogerProductId, Source::CostcoItem, Source::TargetTcin, Source::TargetDpci, Source::ReceiptCode, Source::Off];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::KrogerUpc13 => "kroger_upc13",
            Source::KrogerProductId => "kroger_product_id",
            Source::CostcoItem => "costco_item",
            Source::TargetTcin => "target_tcin",
            Source::TargetDpci => "target_dpci",
            Source::ReceiptCode => "receipt_code",
            Source::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// Why a raw identifier has no GTIN-14 (`product_ids.no_gtin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoGtin {
    /// A real code, but only meaningful inside one store or company: produce PLUs,
    /// random-weight and in-store codes, coupons (GS1 restricted circulation numbers).
    Restricted,
    /// Not a well-formed code for its source (wrong length, letters, bad check digit).
    Invalid,
    /// Might match a GTIN, but only a person can say which (Costco items, receipt codes
    /// of an unknown form).
    Unconfirmed,
    /// The retailer's own id (Target TCIN or DPCI); its GTIN comes from elsewhere.
    StoreId,
}

impl NoGtin {
    pub fn as_str(self) -> &'static str {
        match self {
            NoGtin::Restricted => "restricted",
            NoGtin::Invalid => "invalid",
            NoGtin::Unconfirmed => "unconfirmed",
            NoGtin::StoreId => "store_id",
        }
    }
}

/// A GTIN-14 (14 digits, valid check digit, globally unique), or why there isn't one.
pub type Normalized = Result<String, NoGtin>;

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The GS1 check digit for a code's digits without it (any length): from the right,
/// weights 3, 1, 3, 1…; the digit that brings the sum to a multiple of ten.
pub fn check_digit(body: &str) -> Option<char> {
    if !all_digits(body) {
        return None;
    }
    let sum: u32 = body.bytes().rev().enumerate().map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 3 } else { 1 }).sum();
    Some(char::from(b'0' + ((10 - sum % 10) % 10) as u8))
}

/// Whether a GTIN-8, UPC-A (GTIN-12), EAN-13 (GTIN-13) or GTIN-14 ends in its right check digit.
pub fn valid_gtin(code: &str) -> bool {
    matches!(code.len(), 8 | 12 | 13 | 14) && all_digits(code) && check_digit(&code[..code.len() - 1]) == code.chars().last()
}

/// A GTIN-14 that is a real, global product code; store-only and coupon ranges are not.
fn global(g: String) -> Normalized {
    debug_assert!(g.len() == 14 && valid_gtin(&g));
    if g.bytes().all(|b| b == b'0') {
        return Err(NoGtin::Invalid);
    }
    let g13 = &g[1..];
    let restricted = g.starts_with('9') // indicator 9: variable-measure trade item
        // GTIN-13 020-029, 040-049 (UPC-A number systems 2 and 4: random weight, in-store),
        // 050-059 (UPC coupons), 200-299 (in-store), 980-999 (coupons, refunds)
        || ["02", "04", "05", "2", "98", "99"].iter().any(|p| g13.starts_with(p))
        // GTIN-8 0xxxxxxx and 2xxxxxxx are restricted too, and so is anything with seven or
        // more leading zeros (a Kroger produce code like 0000000004011 is a PLU, not a GTIN).
        || (g.starts_with("000000") && matches!(g.as_bytes()[6], b'0' | b'2'));
    if restricted {
        Err(NoGtin::Restricted)
    } else {
        Ok(g)
    }
}

/// A printed GTIN (GTIN-8, UPC-A, EAN-13 or GTIN-14, check digit included and right) as a
/// GTIN-14: zero-padded on the left. Only ever for codes that carry their check digit.
pub fn gtin14(code: &str) -> Normalized {
    let code = code.trim();
    if !valid_gtin(code) {
        return Err(NoGtin::Invalid);
    }
    global(format!("{code:0>14}"))
}

/// Kroger's 13-digit `upc`: "0" + the first 12 digits of the GTIN-13 (check digit dropped).
/// Whether the raw code happens to end in a valid check digit says nothing (about one in
/// ten do, by chance), so it is never read as a GTIN as it stands.
pub fn kroger_upc13(raw: &str) -> Normalized {
    let raw = raw.trim();
    if raw.len() != 13 || !all_digits(raw) || !raw.starts_with('0') {
        return Err(NoGtin::Invalid);
    }
    let body = &raw[1..];
    let check = check_digit(body).ok_or(NoGtin::Invalid)?;
    global(format!("0{body}{check}"))
}

/// Kroger's `productId`: the same 13-digit form as its upc.
pub fn kroger_product_id(raw: &str) -> Normalized {
    kroger_upc13(raw)
}

/// A Costco item number (digits): never a GTIN until a person confirms a match.
pub fn costco_item(raw: &str) -> Normalized {
    let raw = raw.trim();
    if (1..=10).contains(&raw.len()) && all_digits(raw) {
        Err(NoGtin::Unconfirmed)
    } else {
        Err(NoGtin::Invalid)
    }
}

/// Target's TCIN (digits): Target's own id. Its UPC, when Target gives it, is registered
/// separately and the TCIN points at it.
pub fn target_tcin(raw: &str) -> Normalized {
    let raw = raw.trim();
    if (1..=12).contains(&raw.len()) && all_digits(raw) {
        Err(NoGtin::StoreId)
    } else {
        Err(NoGtin::Invalid)
    }
}

/// Target's DPCI: department-class-item, `123-45-6789` (or the nine digits run together).
pub fn target_dpci(raw: &str) -> Normalized {
    let raw = raw.trim();
    let parts: Vec<&str> = raw.split('-').collect();
    let dashed = parts.len() == 3 && [3, 2, 4].iter().zip(&parts).all(|(n, p)| p.len() == *n && all_digits(p));
    if dashed || (raw.len() == 9 && all_digits(raw)) {
        Err(NoGtin::StoreId)
    } else {
        Err(NoGtin::Invalid)
    }
}

/// A receipt line's code. Its exact form isn't known yet (roadmap V10), so only what is
/// certain is read: a printed GTIN with its right check digit, or a 4-5 digit produce PLU.
/// 13 digits starting with 0 could be Kroger's check-dropped form (which ends in a valid
/// check digit about one time in ten by chance), so it waits for a person, like anything
/// else of unknown form (an 11-digit UPC without its check digit, say).
pub fn receipt_code(raw: &str) -> Normalized {
    let raw = raw.trim();
    if matches!(raw.len(), 4 | 5) && all_digits(raw) {
        return Err(NoGtin::Restricted);
    }
    let maybe_kroger = raw.len() == 13 && raw.starts_with('0');
    if valid_gtin(raw) && !maybe_kroger {
        return gtin14(raw);
    }
    if !raw.is_empty() && raw.len() <= 64 && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Err(NoGtin::Unconfirmed)
    } else {
        Err(NoGtin::Invalid)
    }
}

/// An Open Food Facts code: a printed GTIN (OFF pads UPC-A to 13 digits; both are fine).
pub fn off(raw: &str) -> Normalized {
    gtin14(raw)
}

/// The normalizer for a source.
pub fn normalize(source: Source, raw: &str) -> Normalized {
    match source {
        Source::KrogerUpc13 => kroger_upc13(raw),
        Source::KrogerProductId => kroger_product_id(raw),
        Source::CostcoItem => costco_item(raw),
        Source::TargetTcin => target_tcin(raw),
        Source::TargetDpci => target_dpci(raw),
        Source::ReceiptCode => receipt_code(raw),
        Source::Off => off(raw),
    }
}

// ---------------------------------------------------------------------------
// Registering what was seen.
// ---------------------------------------------------------------------------

/// What a source said a product is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub gtin14: String,
    pub brand: String,
    pub name: String,
    pub size: String,
    /// 'kroger', later 'off' and others. A product's facts are only updated by the
    /// source that wrote them.
    pub provenance: &'static str,
}

/// One raw identifier, when it was seen, and what its normalizer said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub source: Source,
    pub raw_id: String,
    pub norm: Normalized,
    pub at: DateTime<Utc>,
}

/// What to register for products Kroger returned at `at`: a product for each one with a
/// GTIN, and its upc and productId raw. The productId points where its upc does.
pub fn from_kroger(found: &[kroger::Product], at: DateTime<Utc>) -> (Vec<Facts>, Vec<Seen>) {
    let mut facts = Vec::new();
    let mut seen = Vec::new();
    for p in found {
        let upc = kroger_upc13(&p.upc);
        let id = if upc.is_ok() { upc.clone() } else { kroger_product_id(&p.product_id) };
        if let Ok(g) = &upc {
            facts.push(Facts { gtin14: g.clone(), brand: p.brand.clone(), name: p.description.clone(), size: p.size.clone(), provenance: "kroger" });
        }
        seen.push(Seen { source: Source::KrogerUpc13, raw_id: p.upc.clone(), norm: upc, at });
        seen.push(Seen { source: Source::KrogerProductId, raw_id: p.product_id.clone(), norm: id, at });
    }
    (facts, seen)
}

/// What registering changed (rows written; 0 when it was all known already).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub products: u64,
    pub ids: u64,
    pub links: u64,
}

/// Save products and raw ids in one transaction. Idempotent: the same input again
/// writes nothing. A known GTIN on an id is never replaced (a person's confirmation
/// included); `seen_at` only moves forward and `first_seen_at` only back.
pub async fn register(db: &PgPool, facts: &[Facts], seen: &[Seen]) -> sqlx::Result<Changed> {
    // One row per key (Postgres refuses to update a row twice in one statement); later wins.
    let facts: BTreeMap<&str, &Facts> = facts.iter().map(|f| (f.gtin14.as_str(), f)).collect();
    let mut ids: BTreeMap<(Source, &str), &Seen> = BTreeMap::new();
    for s in seen.iter().filter(|s| !s.raw_id.trim().is_empty() && s.raw_id.len() <= 64) {
        let key = (s.source, s.raw_id.as_str());
        if ids.get(&key).is_none_or(|old| old.at <= s.at) {
            ids.insert(key, s);
        }
    }
    let mut changed = Changed::default();
    let mut tx = db.begin().await?;
    let f: Vec<&&Facts> = facts.values().collect();
    changed.products += sqlx::query(
        "INSERT INTO products (gtin14, brand, name, size, provenance)
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[])
         ON CONFLICT (gtin14) DO UPDATE SET brand = excluded.brand, name = excluded.name, size = excluded.size, updated_at = now()
         WHERE products.provenance = excluded.provenance
           AND (products.brand, products.name, products.size) IS DISTINCT FROM (excluded.brand, excluded.name, excluded.size)",
    )
    .bind(f.iter().map(|x| x.gtin14.clone()).collect::<Vec<_>>())
    .bind(f.iter().map(|x| x.brand.clone()).collect::<Vec<_>>())
    .bind(f.iter().map(|x| x.name.clone()).collect::<Vec<_>>())
    .bind(f.iter().map(|x| x.size.clone()).collect::<Vec<_>>())
    .bind(f.iter().map(|x| x.provenance.to_string()).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    // An id with a GTIN nobody described yet still gets its (bare) product.
    let ids: Vec<&&Seen> = ids.values().collect();
    let bare: Vec<(String, String)> = ids.iter().filter_map(|s| s.norm.as_ref().ok().map(|g| (g.clone(), s.source.as_str().to_string()))).collect();
    changed.products += sqlx::query("INSERT INTO products (gtin14, provenance) SELECT * FROM UNNEST($1::text[], $2::text[]) ON CONFLICT (gtin14) DO NOTHING")
        .bind(bare.iter().map(|b| b.0.clone()).collect::<Vec<_>>())
        .bind(bare.iter().map(|b| b.1.clone()).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?
        .rows_affected();
    changed.ids += sqlx::query(
        "INSERT INTO product_ids AS p (source, raw_id, gtin14, no_gtin, first_seen_at, seen_at)
         SELECT s, r, g, n, t, t FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::timestamptz[]) AS u(s, r, g, n, t)
         ON CONFLICT (source, raw_id) DO UPDATE SET
             gtin14 = COALESCE(p.gtin14, excluded.gtin14),
             no_gtin = CASE WHEN COALESCE(p.gtin14, excluded.gtin14) IS NULL THEN excluded.no_gtin END,
             first_seen_at = LEAST(p.first_seen_at, excluded.first_seen_at),
             seen_at = GREATEST(p.seen_at, excluded.seen_at)
         WHERE (p.gtin14, p.no_gtin, p.first_seen_at, p.seen_at) IS DISTINCT FROM (
             COALESCE(p.gtin14, excluded.gtin14),
             CASE WHEN COALESCE(p.gtin14, excluded.gtin14) IS NULL THEN excluded.no_gtin END,
             LEAST(p.first_seen_at, excluded.first_seen_at),
             GREATEST(p.seen_at, excluded.seen_at))",
    )
    .bind(ids.iter().map(|s| s.source.as_str().to_string()).collect::<Vec<_>>())
    .bind(ids.iter().map(|s| s.raw_id.clone()).collect::<Vec<_>>())
    .bind(ids.iter().map(|s| s.norm.as_ref().ok().cloned()).collect::<Vec<Option<String>>>())
    .bind(ids.iter().map(|s| s.norm.as_ref().err().map(|w| w.as_str().to_string())).collect::<Vec<Option<String>>>())
    .bind(ids.iter().map(|s| s.at).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(changed)
}

/// The hook: Kroger just returned these products (a search, a refresh, an any-brand look).
/// Registering never gets in Kroger's way: a failure is logged and that's all.
pub async fn seen_at_kroger(db: &PgPool, found: &[kroger::Product]) {
    if found.is_empty() {
        return;
    }
    let (facts, seen) = from_kroger(found, Utc::now());
    if let Err(e) = register(db, &facts, &seen).await {
        eprintln!("products: couldn't register {} Kroger products: {e}", found.len());
    }
}

/// Link items to the products picked for them at Kroger (the trigger does it as a pick is
/// saved; this catches picks from before, and picks whose product was registered later).
async fn link_kroger_picks(db: &PgPool) -> sqlx::Result<u64> {
    Ok(sqlx::query(
        "INSERT INTO item_products (item_id, gtin14, how, linked_at)
         SELECT c.item_id, p.gtin14, 'kroger_pick', c.chosen_at
           FROM kroger_choices c
           JOIN product_ids p ON p.source = 'kroger_product_id' AND p.raw_id = c.product_id AND p.gtin14 IS NOT NULL
         ON CONFLICT (item_id, gtin14) DO NOTHING",
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Everything Kroger already told us (the `kroger_products` cache, newest per product,
/// seen when it was fetched) and every Kroger pick. Run at startup; running it again
/// changes nothing.
pub async fn backfill(db: &PgPool) -> sqlx::Result<Changed> {
    let rows: Vec<(String, DateTime<Utc>)> =
        sqlx::query_as("SELECT DISTINCT ON (product_id) data::text, fetched_at FROM kroger_products ORDER BY product_id, fetched_at DESC")
            .fetch_all(db)
            .await?;
    let mut facts = Vec::new();
    let mut seen = Vec::new();
    for (data, at) in rows {
        let Ok(p) = serde_json::from_str::<kroger::Product>(&data) else { continue };
        let (f, s) = from_kroger(std::slice::from_ref(&p), at);
        facts.extend(f);
        seen.extend(s);
    }
    let mut changed = register(db, &facts, &seen).await?;
    changed.links = link_kroger_picks(db).await?;
    Ok(changed)
}

/// How many products, raw ids (and how many of them have a GTIN), and items mapped.
pub async fn totals(db: &PgPool) -> sqlx::Result<(i64, i64, i64, i64)> {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM products), (SELECT count(*) FROM product_ids),
                (SELECT count(*) FROM product_ids WHERE gtin14 IS NOT NULL),
                (SELECT count(DISTINCT item_id) FROM item_products)",
    )
    .fetch_one(db)
    .await
}

// ---------------------------------------------------------------------------
// Read-only routes (for enrichment, next phase). No app screen uses them yet.
// ---------------------------------------------------------------------------

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/products/{code}", get(product))
        .route("/api/v1/products/{code}/ids", put(confirm_id))
        .route("/api/v1/products/{code}/prices", post(note_price))
        .route("/api/v1/items/{id}/products", get(item_products))
}

/// What the `products` row says (one source's brand, name and size), as a claim to reconcile.
pub struct ProductFacts {
    pub provenance: String,
    pub brand: String,
    pub name: String,
    pub size: String,
}

impl ProductFacts {
    /// The source name the reconciliation knows it by.
    pub fn source(&self) -> &str {
        if self.provenance.starts_with("kroger") {
            "kroger"
        } else {
            &self.provenance
        }
    }
}

#[derive(Deserialize)]
struct CodeQuery {
    /// Read `code` as this source's raw id (`kroger_upc13`, `costco_item`…) instead of a GTIN.
    source: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ProductRow {
    gtin14: String,
    brand: String,
    name: String,
    size: String,
    provenance: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// One product by GTIN (8, 12, 13 or 14 digits with the check digit), or by a raw id with
/// `?source=`: its facts, every raw id that points at it, and the items that mean it.
async fn product(State(app): State<App>, Path(code): Path<String>, Query(q): Query<CodeQuery>) -> AppResult<Json<Value>> {
    let code = code.trim();
    let gtin = match q.source.as_deref() {
        None => gtin14(code).map_err(|why| match why {
            NoGtin::Restricted => AppError::NotFound("that's a store-only code, not a product's GTIN"),
            _ => AppError::Invalid("code must be a GTIN-8, -12, -13 or -14 with its check digit"),
        })?,
        Some(s) => {
            let source = Source::parse(s).ok_or(AppError::Invalid("unknown source"))?;
            let known: Option<Option<String>> = sqlx::query_scalar("SELECT gtin14 FROM product_ids WHERE source = $1 AND raw_id = $2")
                .bind(source.as_str())
                .bind(code)
                .fetch_optional(&app.db)
                .await?;
            known.flatten().or_else(|| normalize(source, code).ok()).ok_or(AppError::NotFound("no product for that id"))?
        }
    };
    let row: ProductRow = sqlx::query_as("SELECT gtin14, brand, name, size, provenance, created_at, updated_at FROM products WHERE gtin14 = $1")
        .bind(&gtin)
        .fetch_optional(&app.db)
        .await?
        .ok_or(AppError::NotFound("no such product"))?;
    let ids: Vec<(String, String, DateTime<Utc>, DateTime<Utc>)> =
        sqlx::query_as("SELECT source, raw_id, first_seen_at, seen_at FROM product_ids WHERE gtin14 = $1 ORDER BY source, raw_id")
            .bind(&gtin)
            .fetch_all(&app.db)
            .await?;
    let items: Vec<(Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT i.id, i.name, ip.how, ip.linked_at FROM item_products ip JOIN items i ON i.id = ip.item_id
         WHERE ip.gtin14 = $1 ORDER BY lower(i.name)",
    )
    .bind(&gtin)
    .fetch_all(&app.db)
    .await?;
    // Only the cache: no request ever waits on Open Food Facts or FoodData Central.
    let mine = ProductFacts { provenance: row.provenance.clone(), brand: row.brand.clone(), name: row.name.clone(), size: row.size.clone() };
    let enrichment = crate::enrich::view(&mine, &crate::enrich::rows(&app.db, &gtin).await?);
    Ok(Json(json!({
        "gtin14": row.gtin14, "brand": row.brand, "name": row.name, "size": row.size, "provenance": row.provenance,
        "createdAt": row.created_at, "updatedAt": row.updated_at,
        "ids": ids.into_iter().map(|(s, r, f, at)| json!({ "source": s, "rawId": r, "firstSeenAt": f, "seenAt": at })).collect::<Vec<_>>(),
        "items": items.into_iter().map(|(id, name, how, at)| json!({ "id": id, "name": name, "how": how, "linkedAt": at })).collect::<Vec<_>>(),
        "enrichment": enrichment,
        "prices": prices_of(&app.db, &gtin).await?,
    })))
}

/// The newest price noted by hand for each store.
async fn prices_of(db: &PgPool, gtin: &str) -> AppResult<Vec<Value>> {
    let rows: Vec<(String, i32, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT DISTINCT ON (lower(store)) store, cents, package, noted_by, noted_at FROM product_prices
          WHERE gtin14 = $1 ORDER BY lower(store), noted_at DESC, id DESC",
    )
    .bind(gtin)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(store, cents, package, by, at)| json!({ "store": store, "cents": cents, "package": package, "notedBy": by, "notedAt": at, "source": "manual" }))
        .collect())
}

/// A product's GTIN-14 from the path's code, refusing the way GET does.
fn gtin_of(code: &str) -> AppResult<String> {
    gtin14(code.trim()).map_err(|why| match why {
        NoGtin::Restricted => AppError::NotFound("that's a store-only code, not a product's GTIN"),
        _ => AppError::Invalid("code must be a GTIN-8, -12, -13 or -14 with its check digit"),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmBody {
    source: String,
    raw_id: String,
}

/// A person says "this Costco item number / Target TCIN / DPCI is this product". There is no
/// way to learn that from the retailer, so nothing guesses it. Only Costco, Target and
/// receipt codes can be confirmed (Kroger's ids are read, not asked). Confirming again does
/// nothing; an id already matched to a different product is a conflict, never replaced.
async fn confirm_id(State(app): State<App>, Path(code): Path<String>, Json(body): Json<ConfirmBody>) -> AppResult<Json<Value>> {
    let gtin = gtin_of(&code)?;
    let source = Source::parse(&body.source).ok_or(AppError::Invalid("unknown source"))?;
    if !matches!(source, Source::CostcoItem | Source::TargetTcin | Source::TargetDpci | Source::ReceiptCode) {
        return Err(AppError::Invalid("only costco_item, target_tcin, target_dpci or receipt_code can be confirmed by hand"));
    }
    let raw = body.raw_id.trim();
    if !matches!(normalize(source, raw), Err(NoGtin::Unconfirmed | NoGtin::StoreId)) || raw.is_empty() || raw.len() > 64 {
        return Err(AppError::Invalid("that isn't a well-formed id for that source"));
    }
    let mut tx = app.db.begin().await?;
    let created = sqlx::query("INSERT INTO products (gtin14, provenance) VALUES ($1, $2) ON CONFLICT (gtin14) DO NOTHING")
        .bind(&gtin)
        .bind(source.as_str())
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0;
    let known: Option<Option<String>> = sqlx::query_scalar("SELECT gtin14 FROM product_ids WHERE source = $1 AND raw_id = $2 FOR UPDATE")
        .bind(source.as_str())
        .bind(raw)
        .fetch_optional(&mut *tx)
        .await?;
    match known.flatten() {
        Some(g) if g != gtin => return Err(AppError::Conflict("that id is already matched to another product")),
        Some(_) => {}
        None => {
            // Only a row with no GTIN yet takes one; a race with another confirmation loses here.
            let wrote = sqlx::query(
                "INSERT INTO product_ids AS p (source, raw_id, gtin14, no_gtin) VALUES ($1, $2, $3, NULL)
                 ON CONFLICT (source, raw_id) DO UPDATE SET gtin14 = excluded.gtin14, no_gtin = NULL, seen_at = now()
                 WHERE p.gtin14 IS NULL",
            )
            .bind(source.as_str())
            .bind(raw)
            .bind(&gtin)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if wrote == 0 {
                return Err(AppError::Conflict("that id is already matched to another product"));
            }
        }
    }
    tx.commit().await?;
    Ok(Json(json!({ "gtin14": gtin, "source": source.as_str(), "rawId": raw, "confirmed": true, "productCreated": created })))
}

#[derive(Deserialize)]
struct PriceBody {
    store: String,
    cents: i64,
    #[serde(default)]
    package: String,
}

/// A price somebody read off a shelf or a receipt (Costco and Target have no API Kitchen Brain
/// may use). Integer cents; the same price for the same store and package noted again within
/// ten minutes is the same note (a retried tap), not a second one.
async fn note_price(State(app): State<App>, headers: HeaderMap, Path(code): Path<String>, Json(body): Json<PriceBody>) -> AppResult<Json<Value>> {
    let gtin = gtin_of(&code)?;
    let store = body.store.split_whitespace().collect::<Vec<_>>().join(" ");
    if store.is_empty() || store.chars().count() > 40 || store.chars().any(char::is_control) {
        return Err(AppError::Invalid("store is 1-40 characters"));
    }
    let package = body.package.trim();
    if package.chars().count() > 40 || package.chars().any(char::is_control) {
        return Err(AppError::Invalid("package is at most 40 characters"));
    }
    if !(1..=10_000_000).contains(&body.cents) {
        return Err(AppError::Invalid("cents is a whole number from 1 to 10000000"));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM products WHERE gtin14 = $1)").bind(&gtin).fetch_one(&app.db).await?;
    if !exists {
        return Err(AppError::NotFound("no such product"));
    }
    // Two taps at the same instant would both pass the duplicate check below; one lock per (product, store) makes the
    // second wait for the first to commit and then see its row.
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text || '|' || lower($2::text), 0))").bind(&gtin).bind(&store).execute(&mut *tx).await?;
    let added = sqlx::query(
        "INSERT INTO product_prices (gtin14, store, cents, package, noted_by)
         SELECT $1::text, $2::text, $3::int, $4::text, $5::text WHERE NOT EXISTS (
             SELECT 1 FROM product_prices WHERE gtin14 = $1::text AND lower(store) = lower($2::text) AND cents = $3::int AND package = $4::text
                AND noted_at > now() - interval '10 minutes')",
    )
    .bind(&gtin)
    .bind(&store)
    .bind(body.cents as i32)
    .bind(package)
    .bind(crate::who(&headers))
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    tx.commit().await?;
    Ok(Json(json!({ "gtin14": gtin, "noted": added, "prices": prices_of(&app.db, &gtin).await? })))
}

/// The products an item means.
async fn item_products(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let name: String =
        sqlx::query_scalar("SELECT name FROM items WHERE id = $1").bind(id).fetch_optional(&app.db).await?.ok_or(AppError::NotFound("no such item"))?;
    type Row = (String, String, String, String, String, String, DateTime<Utc>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.gtin14, p.brand, p.name, p.size, p.provenance, ip.how, ip.linked_at
           FROM item_products ip JOIN products p ON p.gtin14 = ip.gtin14
          WHERE ip.item_id = $1 ORDER BY ip.linked_at DESC, p.gtin14",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    let products: Vec<Value> = rows
        .into_iter()
        .map(|(g, brand, pname, size, prov, how, at)| {
            json!({ "gtin14": g, "brand": brand, "name": pname, "size": size, "provenance": prov, "how": how, "linkedAt": at })
        })
        .collect();
    Ok(Json(json!({ "item": { "id": id, "name": name }, "products": products })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kroger codes from the G9's cache, and the GTINs Open Food Facts knows them by
    /// (each looked up 2026-12-16: the GTIN found, the raw 13 digits not, but for Oatly's,
    /// which a stray OFF record happens to use).
    const VERIFIED: [(&str, &str, &str); 4] = [
        ("0001111041550", "00011110415509", "Fred Meyer 2% Reduced Fat Milk Gallon"),
        ("0019064664101", "00190646641016", "Oatly Dairy Free Original Oatmilk"),
        ("0005100012114", "00051000121141", "Swanson Chicken Broth 32 oz"),
        ("0071514151471", "00715141514711", "Eggland's Best Cage Free Large White Eggs"),
    ];

    #[test]
    fn kroger_upc13_matches_the_four_verified_products() {
        for (raw, gtin, what) in VERIFIED {
            assert_eq!(kroger_upc13(raw), Ok(gtin.to_string()), "{what}");
            assert_eq!(kroger_product_id(raw), Ok(gtin.to_string()), "{what}");
            assert_ne!(format!("{raw:0>14}"), gtin, "naive padding would mis-key {what}");
        }
        // The audit's example: Kroger 2% Milk 0001111041700 is UPC-A 011110417008.
        assert_eq!(kroger_upc13("0001111041700"), Ok("00011110417008".into()));
    }

    #[test]
    fn a_kroger_code_that_happens_to_look_valid_is_still_rekeyed() {
        // 0001111003850 ends in a valid EAN-13 check digit by chance; it is still a code with
        // its check dropped. Its own GTIN's check digit is 0 (the sum is a multiple of ten).
        assert!(valid_gtin("0001111003850"));
        assert_eq!(kroger_upc13("0001111003850"), Ok("00011110038500".into()));
    }

    #[test]
    fn kroger_store_codes_and_malformed_ones_have_no_gtin() {
        assert_eq!(kroger_upc13("0000000004011"), Err(NoGtin::Restricted), "banana PLU 4011");
        assert_eq!(kroger_upc13("0020055000000"), Err(NoGtin::Restricted), "random-weight (UPC number system 2)");
        assert_eq!(kroger_upc13("0000000000001"), Err(NoGtin::Restricted));
        assert_eq!(kroger_upc13("0000000000000"), Err(NoGtin::Invalid), "all zeros");
        for bad in ["", "0001", "001111041700", "00011110417000", "1001111041700", "000111104170X", " "] {
            assert_eq!(kroger_upc13(bad), Err(NoGtin::Invalid), "{bad:?}");
        }
        assert_eq!(kroger_upc13(" 0001111041550 "), Ok("00011110415509".into()), "surrounding spaces are trimmed");
    }

    #[test]
    fn gs1_check_digits() {
        assert_eq!(check_digit("400638133393"), Some('1'));
        assert_eq!(check_digit("03600029145"), Some('2'));
        assert_eq!(check_digit("9638507"), Some('4'));
        assert_eq!(check_digit("1001234567890"), Some('2'));
        assert_eq!(check_digit("001111003850"), Some('0'), "sum already a multiple of ten");
        assert_eq!(check_digit("0"), Some('0'));
        assert_eq!(check_digit(""), None);
        assert_eq!(check_digit("12a4"), None);
        assert!(valid_gtin("4006381333931") && valid_gtin("036000291452") && valid_gtin("96385074") && valid_gtin("10012345678902"));
        assert!(!valid_gtin("4006381333932"), "wrong check digit");
        assert!(!valid_gtin("03600029145"), "11 digits");
        assert!(!valid_gtin("400638133393100"), "15 digits");
        assert!(!valid_gtin("4006381333９31"), "non-ASCII digit");
    }

    #[test]
    fn printed_gtins_pad_to_fourteen() {
        assert_eq!(gtin14("036000291452"), Ok("00036000291452".into()), "UPC-A");
        assert_eq!(gtin14("4006381333931"), Ok("04006381333931".into()), "EAN-13");
        assert_eq!(gtin14("96385074"), Ok("00000096385074".into()), "GTIN-8");
        assert_eq!(gtin14("10012345678902"), Ok("10012345678902".into()), "GTIN-14 case");
        assert_eq!(gtin14("011110838360"), Ok("00011110838360".into()), "FDC's UPC-A");
        assert_eq!(gtin14("0011110838360"), Ok("00011110838360".into()), "OFF's 13-digit form of the same");
        assert_eq!(gtin14("036000291453"), Err(NoGtin::Invalid));
        assert_eq!(gtin14("00000000000000"), Err(NoGtin::Invalid));
        assert_eq!(gtin14(""), Err(NoGtin::Invalid));
    }

    #[test]
    fn restricted_circulation_ranges_are_not_products() {
        let with_check = |body: &str| format!("{body}{}", check_digit(body).unwrap());
        for body in ["21234567890", "41234567890", "51234567890"] {
            // UPC-A number systems 2 (random weight), 4 (in-store), 5 (coupons)
            assert_eq!(gtin14(&with_check(body)), Err(NoGtin::Restricted), "{body}");
        }
        for body in ["200000000001", "299999999999", "981234567890", "991234567890"] {
            assert_eq!(gtin14(&with_check(body)), Err(NoGtin::Restricted), "{body}");
        }
        assert_eq!(gtin14(&with_check("0123456")), Err(NoGtin::Restricted), "GTIN-8 starting 0");
        assert_eq!(gtin14(&with_check("2123456")), Err(NoGtin::Restricted), "GTIN-8 starting 2");
        assert_eq!(gtin14(&with_check("9123456789012")), Err(NoGtin::Restricted), "variable-measure indicator 9");
        assert!(gtin14(&with_check("978030640615")).is_ok(), "an ISBN is a real GTIN");
    }

    #[test]
    fn costco_and_target_ids_stay_raw() {
        assert_eq!(costco_item("1234567"), Err(NoGtin::Unconfirmed));
        assert_eq!(costco_item("036000291452"), Err(NoGtin::Invalid), "too long for an item number");
        assert_eq!(costco_item("12-34"), Err(NoGtin::Invalid));
        assert_eq!(target_tcin("12345678"), Err(NoGtin::StoreId));
        assert_eq!(target_tcin("A1234"), Err(NoGtin::Invalid));
        assert_eq!(target_dpci("123-45-6789"), Err(NoGtin::StoreId));
        assert_eq!(target_dpci("123456789"), Err(NoGtin::StoreId));
        assert_eq!(target_dpci("12-345-6789"), Err(NoGtin::Invalid));
        assert_eq!(target_dpci("123-45-678"), Err(NoGtin::Invalid));
    }

    #[test]
    fn receipt_codes_only_read_what_is_certain() {
        assert_eq!(receipt_code("036000291452"), Ok("00036000291452".into()));
        assert_eq!(receipt_code("4011"), Err(NoGtin::Restricted), "produce PLU");
        assert_eq!(receipt_code("94011"), Err(NoGtin::Restricted), "organic PLU");
        assert_eq!(receipt_code("03600029145"), Err(NoGtin::Unconfirmed), "11 digits: no guessing");
        assert_eq!(receipt_code("0001111041550"), Err(NoGtin::Unconfirmed), "Kroger form on a receipt: not assumed until V10");
        assert_eq!(receipt_code("0001111003850"), Err(NoGtin::Unconfirmed), "looks like a valid EAN-13, may be Kroger's form");
        assert_eq!(receipt_code("4006381333931"), Ok("04006381333931".into()), "an EAN-13 not starting with 0");
        assert_eq!(receipt_code("bad code!"), Err(NoGtin::Invalid));
    }

    #[test]
    fn off_codes_are_printed_gtins() {
        assert_eq!(off("0011110415509"), Ok("00011110415509".into()));
        assert_eq!(off("0001111041550"), Err(NoGtin::Invalid), "a raw Kroger code is not an OFF code");
    }

    #[test]
    fn every_source_has_a_normalizer_and_a_name() {
        for s in Source::ALL {
            assert_eq!(Source::parse(s.as_str()), Some(s));
            let _ = normalize(s, "036000291452");
        }
        assert_eq!(normalize(Source::KrogerUpc13, "0001111041550"), Ok("00011110415509".into()));
        assert_eq!(Source::parse("kroger"), None);
    }

    #[test]
    fn a_kroger_product_registers_its_upc_and_product_id() {
        let at = Utc::now();
        let p = kroger::Product {
            product_id: "0001111041550".into(),
            upc: "0001111041550".into(),
            brand: "Fred Meyer".into(),
            description: "Fred Meyer 2% Reduced Fat Milk Gallon".into(),
            size: "1 gal".into(),
            ..Default::default()
        };
        let banana = kroger::Product { product_id: "0000000004011".into(), upc: "0000000004011".into(), description: "Banana".into(), ..Default::default() };
        let (facts, seen) = from_kroger(&[p, banana], at);
        assert_eq!(facts.len(), 1, "a PLU is no product");
        assert_eq!((facts[0].gtin14.as_str(), facts[0].size.as_str(), facts[0].provenance), ("00011110415509", "1 gal", "kroger"));
        let sources: Vec<(&str, &str, Normalized)> = seen.iter().map(|s| (s.source.as_str(), s.raw_id.as_str(), s.norm.clone())).collect();
        assert_eq!(
            sources,
            vec![
                ("kroger_upc13", "0001111041550", Ok("00011110415509".into())),
                ("kroger_product_id", "0001111041550", Ok("00011110415509".into())),
                ("kroger_upc13", "0000000004011", Err(NoGtin::Restricted)),
                ("kroger_product_id", "0000000004011", Err(NoGtin::Restricted)),
            ]
        );
    }
}
