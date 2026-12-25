//! Product enrichment (roadmap phase 2): what Open Food Facts and USDA FoodData Central say
//! about the products the household has, kept in `product_facts` with where each fact came
//! from, when, and under which license.
//!
//! The rules this module keeps:
//!  - Nothing is invented. A fact is stored only when the source returned it; anything else
//!    is absent and shown as unknown. An empty allergen list from Open Food Facts means
//!    "nobody filled it in" as often as "none", so it is stored as unknown, never as "free of".
//!  - Fetching happens only here, in the background (`spawn`), for products linked to an
//!    item (`item_products`), a few at a time with a pause between calls. The HTTP routes
//!    only read the cache, so no request ever waits on the internet, and with no network (or
//!    `ENRICHMENT` unset, which is the default) Kitchen Brain behaves exactly as before: the facts are just absent.
//!  - Open Food Facts is asked by barcode, with a User-Agent that says what we are and no
//!    household data. FoodData Central needs a key (`FDC_API_KEY`); without one it is off.
//!    It is only asked for what Open Food Facts doesn't have (no entry, or no ingredients).
//!  - Pictures are never fetched. The page's CSP allows images from Kitchen Brain only, so the
//!    picture URL is kept as a plain string (`imageUrl`) and nothing may load it.
//!  - Licenses: Open Food Facts is ODbL (attribution and share-alike for the database; the
//!    attribution string is part of what the API returns). FoodData Central is CC0.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::products;
use crate::reconcile::{self, Claim, Kind};

pub const OFF_LICENSE: &str = "ODbL 1.0 (Open Food Facts database; contents DbCL 1.0)";
pub const FDC_LICENSE: &str = "CC0 1.0 (USDA FoodData Central)";
pub const OFF_ATTRIBUTION: &str = "Contains information from Open Food Facts contributors, made available under the Open Database License (ODbL).";
pub const FDC_ATTRIBUTION: &str = "Source: U.S. Department of Agriculture, FoodData Central.";

/// How long a found row is trusted, how long a miss is remembered, by source (days).
const OFF_FOUND_DAYS: i64 = 90;
const OFF_MISS_DAYS: i64 = 14;
const FDC_FOUND_DAYS: i64 = 180;
const FDC_MISS_DAYS: i64 = 30;
/// Longest wait after a failed fetch (hours); it doubles from one hour.
const MAX_BACKOFF_HOURS: i64 = 24 * 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Off,
    Fdc,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Off => "off",
            Source::Fdc => "fdc",
        }
    }

    pub fn license(self) -> &'static str {
        match self {
            Source::Off => OFF_LICENSE,
            Source::Fdc => FDC_LICENSE,
        }
    }

    fn found_days(self) -> i64 {
        match self {
            Source::Off => OFF_FOUND_DAYS,
            Source::Fdc => FDC_FOUND_DAYS,
        }
    }

    fn miss_days(self) -> i64 {
        match self {
            Source::Off => OFF_MISS_DAYS,
            Source::Fdc => FDC_MISS_DAYS,
        }
    }
}

/// The facts one source returned. Every field is optional: absent means unknown.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    /// The package size as the source wrote it ("64 fl oz").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingredients: Option<String>,
    /// Allergen keys ("milk", "gluten", "sesame-seeds"). None = the source didn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allergens: Option<Vec<String>>,
    /// "May contain" keys, same form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traces: Option<Vec<String>>,
    /// Per 100 g (or 100 ml): energyKcal, fatG, saturatedFatG, carbohydratesG, sugarsG,
    /// fiberG, proteinG, sodiumMg. Only the ones the source returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nutrition_per_100g: Option<BTreeMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving: Option<String>,
    /// A picture's address, kept as text. Never fetched: the CSP only allows our own images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fetched {
    pub source_id: String,
    pub facts: Facts,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // one per fetch, never stored in bulk
pub enum Reply {
    Found(Fetched),
    /// The source answered and has nothing under this barcode.
    NotFound,
}

/// The answer wasn't what the source documents (not JSON, wrong shape).
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
}

/// The amounts as the source gave them, to three decimals (OFF returns 2.08333333333333).
fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Open Food Facts allergen tags: "en:milk" -> "milk". An empty list is unknown.
fn tags(v: &Value, key: &str) -> Option<Vec<String>> {
    let list: Vec<String> = v
        .get(key)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|t| t.strip_prefix("en:").unwrap_or(t).trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    (!list.is_empty()).then_some(list)
}

/// What Open Food Facts' `/api/v2/product/{code}.json?fields=...` said.
pub fn parse_off(body: &str) -> Result<Reply, Unreadable> {
    let v: Value = serde_json::from_str(body).map_err(|_| Unreadable)?;
    match v.get("status").and_then(Value::as_i64) {
        Some(1) => {}
        Some(0) => return Ok(Reply::NotFound),
        _ => return Err(Unreadable),
    }
    let p = v.get("product").filter(|p| p.is_object()).ok_or(Unreadable)?;
    let source_id = text(&v, "code").or_else(|| text(p, "code")).ok_or(Unreadable)?;
    let english = p.get("lang").and_then(Value::as_str).is_none_or(|l| l == "en");
    let ingredients =
        text(p, "ingredients_text_en").or_else(|| if english { text(p, "ingredients_text") } else { None }).map(|s| s.chars().take(4000).collect());
    let nutriments = p.get("nutriments").cloned().unwrap_or(Value::Null);
    let mut n = BTreeMap::new();
    for (key, name) in [
        ("energy-kcal_100g", "energyKcal"),
        ("fat_100g", "fatG"),
        ("saturated-fat_100g", "saturatedFatG"),
        ("carbohydrates_100g", "carbohydratesG"),
        ("sugars_100g", "sugarsG"),
        ("fiber_100g", "fiberG"),
        ("proteins_100g", "proteinG"),
    ] {
        if let Some(x) = num(&nutriments, key) {
            n.insert(name.to_string(), round3(x));
        }
    }
    // OFF counts sodium in grams.
    if let Some(g) = num(&nutriments, "sodium_100g") {
        n.insert("sodiumMg".to_string(), round3(g * 1000.0));
    }
    Ok(Reply::Found(Fetched {
        source_id,
        facts: Facts {
            name: text(p, "product_name"),
            brand: text(p, "brands"),
            size: text(p, "quantity"),
            ingredients,
            allergens: tags(p, "allergens_tags"),
            traces: tags(p, "traces_tags"),
            nutrition_per_100g: (!n.is_empty()).then_some(n),
            serving: text(p, "serving_size"),
            image_url: text(p, "image_front_url").filter(|u| u.starts_with("https://")),
        },
    }))
}

/// What FoodData Central's `/v1/foods/search?dataType=Branded` said. Only a result whose
/// own GTIN is this product's counts: a search hit that merely looks similar is no answer.
/// FDC has no allergen field, so allergens stay unknown.
pub fn parse_fdc(body: &str, gtin14: &str) -> Result<Reply, Unreadable> {
    let v: Value = serde_json::from_str(body).map_err(|_| Unreadable)?;
    let foods = v.get("foods").and_then(Value::as_array).ok_or(Unreadable)?;
    let Some(f) = foods.iter().find(|f| f.get("gtinUpc").and_then(Value::as_str).and_then(|g| products::gtin14(g.trim()).ok()).is_some_and(|g| g == gtin14))
    else {
        return Ok(Reply::NotFound);
    };
    let source_id = f.get("fdcId").and_then(Value::as_i64).map(|i| i.to_string()).ok_or(Unreadable)?;
    let mut n = BTreeMap::new();
    for nutrient in f.get("foodNutrients").and_then(Value::as_array).into_iter().flatten() {
        let (Some(number), Some(value)) = (text(nutrient, "nutrientNumber"), num(nutrient, "value")) else { continue };
        let unit = text(nutrient, "unitName").unwrap_or_default().to_uppercase();
        let (name, amount) = match (number.as_str(), unit.as_str()) {
            ("208", "KCAL") => ("energyKcal", value),
            ("204", "G") => ("fatG", value),
            ("606", "G") => ("saturatedFatG", value),
            ("205", "G") => ("carbohydratesG", value),
            ("269", "G") => ("sugarsG", value),
            ("291", "G") => ("fiberG", value),
            ("203", "G") => ("proteinG", value),
            ("307", "MG") => ("sodiumMg", value),
            ("307", "G") => ("sodiumMg", value * 1000.0),
            _ => continue,
        };
        n.entry(name.to_string()).or_insert(round3(amount));
    }
    let serving = match (text(f, "householdServingFullText"), num(f, "servingSize"), text(f, "servingSizeUnit")) {
        (Some(h), _, _) => Some(h),
        (None, Some(s), Some(u)) => Some(format!("{s} {u}").to_lowercase()),
        _ => None,
    };
    Ok(Reply::Found(Fetched {
        source_id,
        facts: Facts {
            name: text(f, "description"),
            brand: text(f, "brandName").or_else(|| text(f, "brandOwner")),
            size: text(f, "packageWeight"),
            ingredients: text(f, "ingredients").map(|s| s.chars().take(4000).collect()),
            allergens: None,
            traces: None,
            nutrition_per_100g: (!n.is_empty()).then_some(n),
            serving,
            image_url: None,
        },
    }))
}

// ---------------------------------------------------------------------------
// The client.
// ---------------------------------------------------------------------------

const OFF_FIELDS: &str =
    "code,product_name,brands,quantity,ingredients_text,ingredients_text_en,allergens_tags,traces_tags,nutriments,serving_size,image_front_url,lang";

#[derive(Debug, PartialEq, Eq)]
pub enum FetchErr {
    /// No answer (offline, DNS, timeout, 5xx, or a redirect we don't follow).
    Down,
    /// The source asked us to slow down (429): stop for now.
    Busy,
    /// Another refusal (a bad key, a malformed request).
    Refused(u16),
    /// An answer that isn't the documented shape.
    Unreadable,
}

pub struct Enricher {
    http: reqwest::Client,
    off_base: String,
    fdc_base: String,
    fdc_key: Option<String>,
    /// Pause between two calls in one run (keeps us under both sources' limits).
    pub pause: Duration,
}

impl Enricher {
    pub fn new(off_base: &str, fdc_base: &str, fdc_key: Option<String>, pause: Duration) -> Enricher {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("KitchenBrain/{} (self-hosted household pantry; barcode lookups only)", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("http client");
        Enricher { http, off_base: off_base.trim_end_matches('/').into(), fdc_base: fdc_base.trim_end_matches('/').into(), fdc_key, pause }
    }

    /// Whether the switch value turns enrichment on: only `on` (or 1/true/yes). Unset, empty or
    /// anything else is off, because every lookup sends a household product barcode to the
    /// internet and that has to be the owner's choice.
    pub fn switch_is_on(value: Option<&str>) -> bool {
        value.is_some_and(|v| matches!(v.trim().to_lowercase().as_str(), "on" | "1" | "true" | "yes"))
    }

    /// From the environment: OFF unless `ENRICHMENT=on`. `FDC_API_KEY` then turns FoodData
    /// Central on. None when not opted in. The key is never printed.
    pub fn from_env() -> Option<Enricher> {
        if !Self::switch_is_on(std::env::var("ENRICHMENT").ok().as_deref()) {
            return None;
        }
        let key = std::env::var("FDC_API_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        Some(Enricher::new("https://world.openfoodfacts.org", "https://api.nal.usda.gov", key, Duration::from_secs(5)))
    }

    pub fn has_fdc(&self) -> bool {
        self.fdc_key.is_some()
    }

    async fn get(&self, req: reqwest::RequestBuilder) -> Result<String, FetchErr> {
        let res = req.send().await.map_err(|_| FetchErr::Down)?;
        match res.status().as_u16() {
            200..=299 => res.text().await.map_err(|_| FetchErr::Down),
            429 => Err(FetchErr::Busy),
            s if s >= 500 => Err(FetchErr::Down),
            s if (300..400).contains(&s) => Err(FetchErr::Down),
            s => Err(FetchErr::Refused(s)),
        }
    }

    /// Open Food Facts keeps UPC-A and EAN-13 as the 13-digit code, so a GTIN-14 with a
    /// leading 0 is asked as 13 digits.
    pub fn off_code(gtin14: &str) -> &str {
        gtin14.strip_prefix('0').unwrap_or(gtin14)
    }

    pub async fn off(&self, gtin14: &str) -> Result<Reply, FetchErr> {
        let url = format!("{}/api/v2/product/{}.json", self.off_base, Self::off_code(gtin14));
        let body = self.get(self.http.get(url).query(&[("fields", OFF_FIELDS)])).await?;
        parse_off(&body).map_err(|_| FetchErr::Unreadable)
    }

    pub async fn fdc(&self, gtin14: &str) -> Result<Reply, FetchErr> {
        let Some(key) = &self.fdc_key else { return Ok(Reply::NotFound) };
        let url = format!("{}/fdc/v1/foods/search", self.fdc_base);
        let req = self.http.get(url).header("X-Api-Key", key).query(&[("query", gtin14), ("dataType", "Branded"), ("pageSize", "5")]);
        let body = self.get(req).await?;
        parse_fdc(&body, gtin14).map_err(|_| FetchErr::Unreadable)
    }
}

// ---------------------------------------------------------------------------
// The cache.
// ---------------------------------------------------------------------------

/// A product that needs a fetch from a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    pub gtin14: String,
    pub source: Source,
}

/// Products an item means (the household's own) with no row for a source yet, or one past
/// its expiry, oldest first. FoodData Central only for products Open Food Facts has no
/// ingredients for, and only when there's a key.
pub async fn due(db: &PgPool, fdc: bool, limit: i64) -> sqlx::Result<Vec<Due>> {
    let mut out: Vec<Due> = sqlx::query_scalar::<_, String>(
        "SELECT p.gtin14 FROM (SELECT DISTINCT gtin14 FROM item_products) p
           LEFT JOIN product_facts f ON f.gtin14 = p.gtin14 AND f.source = 'off'
          WHERE f.gtin14 IS NULL OR f.expires_at <= now()
          ORDER BY f.expires_at NULLS FIRST, p.gtin14 LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|gtin14| Due { gtin14, source: Source::Off })
    .collect();
    if fdc && (out.len() as i64) < limit {
        let more: Vec<String> = sqlx::query_scalar(
            "SELECT p.gtin14 FROM (SELECT DISTINCT gtin14 FROM item_products) p
               JOIN product_facts o ON o.gtin14 = p.gtin14 AND o.source = 'off' AND o.expires_at > now()
                AND (o.status = 'not_found' OR (o.status = 'found' AND NOT (o.facts ? 'ingredients')))
               LEFT JOIN product_facts f ON f.gtin14 = p.gtin14 AND f.source = 'fdc'
              WHERE f.gtin14 IS NULL OR f.expires_at <= now()
              ORDER BY f.expires_at NULLS FIRST, p.gtin14 LIMIT $1",
        )
        .bind(limit - out.len() as i64)
        .fetch_all(db)
        .await?;
        out.extend(more.into_iter().map(|gtin14| Due { gtin14, source: Source::Fdc }));
    }
    Ok(out)
}

/// Save an answer. A found answer replaces the row. A miss or a failure never replaces facts
/// we already have (the row just comes due again later), so a source going quiet loses
/// nothing. A failed fetch is retried after an hour, then two, four... up to a week.
pub async fn save(db: &PgPool, gtin14: &str, source: Source, result: &Result<Reply, FetchErr>) -> sqlx::Result<()> {
    let existing: Option<(String, i32)> = sqlx::query_as("SELECT status, attempts FROM product_facts WHERE gtin14 = $1 AND source = $2")
        .bind(gtin14)
        .bind(source.as_str())
        .fetch_optional(db)
        .await?;
    let had_facts = existing.as_ref().is_some_and(|(status, _)| status == "found");
    let attempts = match result {
        Err(_) => existing.as_ref().map_or(0, |(_, a)| *a) + 1,
        _ => 0,
    };
    let wait = match result {
        Ok(Reply::Found(_)) => chrono::Duration::days(source.found_days()),
        Ok(Reply::NotFound) => chrono::Duration::days(source.miss_days()),
        Err(_) => chrono::Duration::hours((1_i64 << (attempts - 1).clamp(0, 8)).min(MAX_BACKOFF_HOURS)),
    };
    let expires = Utc::now() + wait;
    if had_facts && !matches!(result, Ok(Reply::Found(_))) {
        // Keep what we know; only when to look again changes.
        sqlx::query("UPDATE product_facts SET expires_at = $3, attempts = $4 WHERE gtin14 = $1 AND source = $2")
            .bind(gtin14)
            .bind(source.as_str())
            .bind(expires)
            .bind(attempts)
            .execute(db)
            .await?;
        return Ok(());
    }
    let (status, source_id, facts) = match result {
        Ok(Reply::Found(f)) => ("found", Some(f.source_id.clone()), serde_json::to_value(&f.facts).unwrap_or_else(|_| json!({}))),
        Ok(Reply::NotFound) => ("not_found", None, json!({})),
        Err(_) => ("error", None, json!({})),
    };
    sqlx::query(
        "INSERT INTO product_facts (gtin14, source, status, source_id, license, fetched_at, expires_at, attempts, facts)
         VALUES ($1, $2, $3, $4, $5, now(), $6, $7, $8::jsonb)
         ON CONFLICT (gtin14, source) DO UPDATE SET status = excluded.status, source_id = excluded.source_id,
             license = excluded.license, fetched_at = now(), expires_at = excluded.expires_at,
             attempts = excluded.attempts, facts = excluded.facts",
    )
    .bind(gtin14)
    .bind(source.as_str())
    .bind(status)
    .bind(source_id)
    .bind(source.license())
    .bind(expires)
    .bind(attempts)
    .bind(facts.to_string())
    .execute(db)
    .await?;
    Ok(())
}

/// What one run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub asked: usize,
    pub found: usize,
    pub missed: usize,
    pub failed: usize,
    /// Stopped early because a source said to slow down.
    pub busy: bool,
}

/// Fetch up to `max` due products, one call at a time with `pause` between calls. Never
/// fails: database trouble ends the run quietly.
pub async fn run_once(db: &PgPool, e: &Enricher, max: usize) -> Run {
    let mut run = Run::default();
    let Ok(due) = due(db, e.has_fdc(), max as i64).await else { return run };
    for (i, d) in due.iter().enumerate() {
        if i > 0 && !e.pause.is_zero() {
            tokio::time::sleep(e.pause).await;
        }
        let result = match d.source {
            Source::Off => e.off(&d.gtin14).await,
            Source::Fdc => e.fdc(&d.gtin14).await,
        };
        run.asked += 1;
        match &result {
            Ok(Reply::Found(_)) => run.found += 1,
            Ok(Reply::NotFound) => run.missed += 1,
            Err(_) => run.failed += 1,
        }
        if save(db, &d.gtin14, d.source, &result).await.is_err() {
            break;
        }
        if result == Err(FetchErr::Busy) {
            run.busy = true;
            break;
        }
    }
    run
}

/// Start the background loop: a minute after startup, then every five minutes, up to five
/// products a time. Quiet unless it fetched something.
pub fn spawn(db: PgPool, e: Enricher) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        loop {
            let run = run_once(&db, &e, 5).await;
            if run.asked > 0 {
                println!(
                    "enrich: asked {}, found {}, no entry {}, failed {}{}",
                    run.asked,
                    run.found,
                    run.missed,
                    run.failed,
                    if run.busy { " (told to slow down)" } else { "" }
                );
            }
            tokio::time::sleep(Duration::from_secs(if run.busy { 3600 } else { 300 })).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Reading it back (the product route).
// ---------------------------------------------------------------------------

/// One cached source row.
#[derive(Clone, Debug)]
pub struct Row {
    pub source: String,
    pub status: String,
    pub source_id: Option<String>,
    pub license: String,
    pub fetched_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub facts: Facts,
}

pub async fn rows(db: &PgPool, gtin14: &str) -> sqlx::Result<Vec<Row>> {
    type Raw = (String, String, Option<String>, String, DateTime<Utc>, DateTime<Utc>, String);
    let raw: Vec<Raw> =
        sqlx::query_as("SELECT source, status, source_id, license, fetched_at, expires_at, facts::text FROM product_facts WHERE gtin14 = $1 ORDER BY source")
            .bind(gtin14)
            .fetch_all(db)
            .await?;
    Ok(raw
        .into_iter()
        .map(|(source, status, source_id, license, fetched_at, expires_at, facts)| Row {
            source,
            status,
            source_id,
            license,
            fetched_at,
            expires_at,
            facts: serde_json::from_str(&facts).unwrap_or_default(),
        })
        .collect())
}

/// Which source to believe first for a field when several have it (a display choice only;
/// every source's value is still listed).
const PRIORITY: [&str; 2] = ["fdc", "off"];

fn found(rows: &[Row]) -> Vec<&Row> {
    let mut f: Vec<&Row> = rows.iter().filter(|r| r.status == "found").collect();
    f.sort_by_key(|r| PRIORITY.iter().position(|p| *p == r.source).unwrap_or(PRIORITY.len()));
    f
}

fn provenance(r: &Row) -> Value {
    json!({ "source": r.source, "sourceId": r.source_id, "fetchedAt": r.fetched_at, "license": r.license })
}

/// One field across the sources that have it: the value to show (first source in priority
/// order), every source's value with its provenance, and `unknown` when no source has it.
fn field<T: Serialize>(rows: &[Row], get: impl Fn(&Facts) -> Option<T>) -> Value {
    let values: Vec<Value> = found(rows)
        .into_iter()
        .filter_map(|r| {
            get(&r.facts).map(|v| {
                let mut p = provenance(r);
                p["value"] = json!(v);
                p
            })
        })
        .collect();
    json!({ "unknown": values.is_empty(), "display": values.first().cloned(), "values": values })
}

/// The product route's `enrichment` object: every field with its provenance or unknown,
/// the reconciled name, brand and size, the nutrition conflicts, and the attributions the
/// licenses call for. `product` is the row Kroger (or another source) described.
pub fn view(product: &products::ProductFacts, rows: &[Row]) -> Value {
    let claims = |kind: Kind, mine: &str, get: fn(&Facts) -> Option<&String>| {
        let mut c = Vec::new();
        if !mine.trim().is_empty() {
            c.push(Claim { source: product.source().into(), value: mine.into() });
        }
        for r in found(rows) {
            if let Some(v) = get(&r.facts) {
                c.push(Claim { source: r.source.clone(), value: v.clone() });
            }
        }
        reconcile::reconcile(kind, &c)
    };
    let name = claims(Kind::Name, &product.name, |f| f.name.as_ref());
    let brand = claims(Kind::Brand, &product.brand, |f| f.brand.as_ref());
    let size = claims(Kind::Size, &product.size, |f| f.size.as_ref());
    let mut conflicts: Vec<String> = Vec::new();
    // Names are worded differently by every source, so a name that differs is shown on the
    // name itself (`reconciled.name.conflict`) but isn't listed here.
    for (label, f) in [("brand", &brand), ("size", &size)] {
        if f.conflict {
            conflicts.push(label.to_string());
        }
    }
    let nutrients: Vec<(&str, &BTreeMap<String, f64>)> =
        found(rows).into_iter().filter_map(|r| r.facts.nutrition_per_100g.as_ref().map(|n| (r.source.as_str(), n))).collect();
    let nutrition_conflicts = if nutrients.len() >= 2 { reconcile::nutrition_conflicts(nutrients[0].1, nutrients[1].1) } else { Vec::new() };
    if !nutrition_conflicts.is_empty() {
        conflicts.push("nutritionPer100g".into());
    }
    let mut attribution = Vec::new();
    if found(rows).iter().any(|r| r.source == "off") {
        attribution.push(OFF_ATTRIBUTION);
    }
    if found(rows).iter().any(|r| r.source == "fdc") {
        attribution.push(FDC_ATTRIBUTION);
    }
    let mut nutrition = field(rows, |f| f.nutrition_per_100g.clone());
    nutrition["conflicts"] = json!(nutrition_conflicts);
    json!({
        "sources": rows.iter().map(|r| json!({
            "source": r.source, "status": r.status, "sourceId": r.source_id, "license": r.license,
            "fetchedAt": r.fetched_at, "refetchAfter": r.expires_at,
        })).collect::<Vec<_>>(),
        "ingredients": field(rows, |f| f.ingredients.clone()),
        "allergens": field(rows, |f| f.allergens.clone()),
        "mayContain": field(rows, |f| f.traces.clone()),
        "packageSize": field(rows, |f| f.size.clone()),
        "nutritionPer100g": nutrition,
        "serving": field(rows, |f| f.serving.clone()),
        // An address only: never fetched or shown (the page's CSP allows our own images only).
        "imageUrl": field(rows, |f| f.image_url.clone()),
        "reconciled": { "name": name, "brand": brand, "size": size },
        "conflicts": conflicts,
        "attribution": attribution,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OAT: &str = include_str!("../tests/data/enrich/off_oatmilk.json");
    const BROTH: &str = include_str!("../tests/data/enrich/off_broth.json");
    const MISS: &str = include_str!("../tests/data/enrich/off_not_found.json");
    const FDC: &str = include_str!("../tests/data/enrich/fdc_broth.json");

    fn found_of(r: Result<Reply, Unreadable>) -> Fetched {
        match r.unwrap() {
            Reply::Found(f) => f,
            Reply::NotFound => panic!("expected a product"),
        }
    }

    #[test]
    fn off_oat_milk_reads_what_is_there_and_nothing_else() {
        let f = found_of(parse_off(OAT));
        assert_eq!(f.source_id, "0190646641016");
        let x = f.facts;
        assert_eq!((x.name.as_deref(), x.brand.as_deref(), x.size.as_deref()), (Some("Oat-Milk"), Some("Oatly"), Some("64 fl oz")));
        assert_eq!(x.allergens, Some(vec!["gluten".to_string()]));
        assert_eq!(x.traces, None, "an empty traces list is unknown, not 'none'");
        assert!(x.ingredients.unwrap().starts_with("Oat Base (Water, Oats)"));
        let n = x.nutrition_per_100g.unwrap();
        assert_eq!((n["energyKcal"], n["fatG"], n["fiberG"]), (50.0, 2.083, 0.833));
        assert!(n.contains_key("sodiumMg"));
        assert!(x.image_url.unwrap().starts_with("https://images.openfoodfacts.org/"));
        assert_eq!(x.serving.as_deref(), Some("1 portion (1 cup)"));
    }

    #[test]
    fn off_broth_converts_sodium_grams_to_milligrams() {
        let x = found_of(parse_off(BROTH)).facts;
        assert_eq!(x.nutrition_per_100g.unwrap()["sodiumMg"], 358.0);
        assert_eq!(x.allergens, Some(vec!["celery".to_string()]));
        assert_eq!(x.size.as_deref(), Some("32oz"));
    }

    #[test]
    fn off_without_the_product_or_with_garbage() {
        assert_eq!(parse_off(MISS), Ok(Reply::NotFound));
        assert_eq!(parse_off("not json"), Err(Unreadable));
        assert_eq!(parse_off("{}"), Err(Unreadable));
        assert_eq!(parse_off(r#"{"status":1,"code":"1"}"#), Err(Unreadable));
        // A product with almost nothing in it: everything else stays unknown.
        let f = found_of(parse_off(r#"{"status":1,"code":"0123","product":{"product_name":"  "}}"#));
        assert_eq!(f.facts, Facts::default());
    }

    #[test]
    fn off_ingredients_in_another_language_are_not_used() {
        let body = r#"{"status":1,"code":"0123","product":{"lang":"fr","ingredients_text":"eau, sel"}}"#;
        assert_eq!(found_of(parse_off(body)).facts.ingredients, None);
        let body = r#"{"status":1,"code":"0123","product":{"lang":"fr","ingredients_text":"eau","ingredients_text_en":"water"}}"#;
        assert_eq!(found_of(parse_off(body)).facts.ingredients.as_deref(), Some("water"));
    }

    #[test]
    fn fdc_branded_reads_by_gtin_and_leaves_allergens_unknown() {
        let f = found_of(parse_fdc(FDC, "00051000121141"));
        assert_eq!(f.source_id, "2775968");
        let x = f.facts;
        assert_eq!((x.brand.as_deref(), x.size.as_deref()), (Some("SWANSON"), Some("32.0 ONZ")));
        assert_eq!(x.allergens, None);
        assert_eq!(x.serving.as_deref(), Some("1 CUP (240mL)"));
        let n = x.nutrition_per_100g.unwrap();
        assert_eq!((n["energyKcal"], n["sodiumMg"], n["proteinG"]), (4.0, 358.0, 0.42));
        assert!(x.ingredients.unwrap().contains("CHICKEN STOCK"));
    }

    #[test]
    fn fdc_only_counts_a_hit_with_the_same_gtin() {
        assert_eq!(parse_fdc(FDC, "00011110415509"), Ok(Reply::NotFound));
        assert_eq!(parse_fdc(r#"{"foods":[]}"#, "00051000121141"), Ok(Reply::NotFound));
        assert_eq!(parse_fdc("{}", "00051000121141"), Err(Unreadable));
    }

    #[test]
    fn enrichment_is_off_unless_the_owner_says_on() {
        assert!(!Enricher::switch_is_on(None), "unset must be off");
        for v in ["", "off", "0", "false", "no", "maybe", "onn"] {
            assert!(!Enricher::switch_is_on(Some(v)), "{v:?} must be off");
        }
        for v in ["on", "ON", " On ", "1", "true", "yes"] {
            assert!(Enricher::switch_is_on(Some(v)), "{v:?} must be on");
        }
    }

    #[test]
    fn off_is_asked_by_the_13_digit_code() {
        assert_eq!(Enricher::off_code("00190646641016"), "0190646641016");
        assert_eq!(Enricher::off_code("10012345678902"), "10012345678902");
    }

    #[test]
    fn the_view_shows_unknown_for_what_no_source_has_and_never_a_picture_to_load() {
        let p = products::ProductFacts {
            provenance: "kroger".into(),
            brand: "Oatly".into(),
            name: "Oatly Dairy Free Original Oatmilk".into(),
            size: "64 fl oz".into(),
        };
        let none = view(&p, &[]);
        assert_eq!(none["ingredients"], json!({ "unknown": true, "display": null, "values": [] }));
        assert_eq!(none["conflicts"], json!([]));
        assert_eq!(none["reconciled"]["size"]["display"]["source"], "kroger");
        let f = found_of(parse_off(OAT)).facts;
        let row = Row {
            source: "off".into(),
            status: "found".into(),
            source_id: Some("0190646641016".into()),
            license: OFF_LICENSE.into(),
            fetched_at: Utc::now(),
            expires_at: Utc::now(),
            facts: f,
        };
        let v = view(&p, &[row]);
        assert_eq!(v["allergens"]["display"]["value"], json!(["gluten"]));
        assert_eq!(v["allergens"]["display"]["license"], OFF_LICENSE);
        assert_eq!(v["conflicts"], json!([]), "64 fl oz and 64 fl oz agree");
        assert_eq!(v["attribution"].as_array().unwrap().len(), 1);
    }
}
