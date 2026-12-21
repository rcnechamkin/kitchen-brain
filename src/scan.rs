//! Photo receipts: a photo of a receipt is stored on the Kitchen Brain volume, read locally (preprocessing + tesseract),
//! turned into a proposal by the deterministic parser (and, optionally, checked against the local job runner's answer),
//! and shown to a person. Only the person's confirm writes anything: it goes through the same receipt ingest as a text
//! receipt, with the person's answers as the decisions, so every rule in `docs/receipts.md` holds (one purchase per item
//! per receipt, the same trip from another source is covered, nothing in the future). See `docs/receipts-photo-api.md`.
//!
//! Retention: the photo is deleted when the scan is confirmed or discarded, and after `KEEP_DAYS` unconfirmed (1 day when
//! failed). The raw OCR text goes with the photo on confirm (it holds the store address, loyalty and card digits and
//! nothing reads it again); the proposal (the lines, matches and prices a person checked) stays with a confirmed scan
//! because taking the receipt back (undo) returns the scan to `ready` with it. A discarded or expired scan loses both.

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{Duration as Span, NaiveDate, NaiveTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::jobs::{Checked, JobError, Jobs};
use crate::receipts::{self, Forced, Line, Parsed, Pick, Prepared, When};
use crate::{ocr, store, App};

/// Largest photo accepted (the phone sends about 300 KB; a raw camera JPEG is 3-8 MB).
pub const MAX_BYTES: usize = 12 * 1024 * 1024;
/// Days an unconfirmed scan keeps its photo and reading.
pub const KEEP_DAYS: i64 = 7;
/// A scan whose reading was started this many times and never finished (each time the process died) is not started
/// again at boot: it is marked failed and left for a person to discard (S2 review MED 1: a crash-loop on one photo).
pub const MAX_TRIES: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Never ask the runner.
    Off,
    /// Ask only when the deterministic reading is not clean.
    Auto,
    /// Always ask (evaluation).
    Always,
}

/// Everything the photo pipeline is configured with (from the environment; tests build their own).
pub struct ScanCfg {
    /// Where photos live; None = capture off.
    pub dir: Option<PathBuf>,
    pub tesseract: String,
    pub psm: u8,
    pub preprocess: bool,
    /// Scale, stretch and deskew only, no binarising (the default; measured best). `RECEIPT_PREPROCESS=full` also binarises.
    pub light: bool,
    pub ocr_timeout: Duration,
    pub jobs: Option<Jobs>,
    pub policy: Policy,
    /// How long a scan waits for the runner before the deterministic reading is used.
    pub model_wait: Duration,
    /// One photo is read at a time (tesseract is the heavy part).
    gate: Semaphore,
    ready: tokio::sync::OnceCell<Option<&'static str>>,
}

impl ScanCfg {
    pub fn from_env() -> ScanCfg {
        let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        ScanCfg {
            dir: env("RECEIPT_IMAGE_DIR").map(PathBuf::from),
            tesseract: env("TESSERACT_BIN").unwrap_or_else(|| "tesseract".into()),
            psm: env("RECEIPT_OCR_PSM").and_then(|v| v.parse().ok()).filter(|p| (3..=13).contains(p)).unwrap_or(6),
            preprocess: env("RECEIPT_PREPROCESS").as_deref() != Some("off"),
            light: env("RECEIPT_PREPROCESS").as_deref() != Some("full"),
            ocr_timeout: Duration::from_secs(env("RECEIPT_OCR_SECS").and_then(|v| v.parse().ok()).unwrap_or(120)),
            jobs: Jobs::from_env(),
            policy: match env("RECEIPT_MODEL").as_deref() {
                Some("off") => Policy::Off,
                Some("always") => Policy::Always,
                _ => Policy::Auto,
            },
            model_wait: Duration::from_secs(env("RECEIPT_MODEL_WAIT_SECS").and_then(|v| v.parse().ok()).unwrap_or(90)),
            gate: Semaphore::new(1),
            ready: tokio::sync::OnceCell::new(),
        }
    }

    /// Capture off (no folder): the default when nothing is configured.
    pub fn off() -> ScanCfg {
        ScanCfg { dir: None, ..ScanCfg::from_env() }
    }

    /// None when capture works; else the reason in a few words. Checked once.
    pub async fn problem(&self) -> Option<&'static str> {
        *self
            .ready
            .get_or_init(|| async {
                match &self.dir {
                    None => Some("no image folder"),
                    Some(d) if !ocr::prepare_dir(d) => Some("no image folder"),
                    Some(_) if !ocr::available(&self.tesseract).await => Some("no tesseract"),
                    Some(_) => None,
                }
            })
            .await
    }
}

/// How long each step took (milliseconds).
#[derive(Debug, Default, Clone, Copy)]
pub struct Timings {
    pub preprocess_ms: u64,
    pub ocr_ms: u64,
    pub parse_ms: u64,
    pub model_ms: Option<u64>,
}

/// Photo bytes -> OCR text.
pub async fn read_text(cfg: &ScanCfg, bytes: &[u8]) -> Result<(String, Timings), String> {
    let mut t = Timings::default();
    // One photo at a time, preprocessing too: a burst of uploads must not hold several decoded pictures at once.
    let _turn = cfg.gate.acquire().await.map_err(|_| "busy".to_string())?;
    let started = Instant::now();
    let input = if cfg.preprocess {
        let b = bytes.to_vec();
        let light = cfg.light;
        tokio::task::spawn_blocking(move || if light { ocr::preprocess_light(&b) } else { ocr::preprocess(&b) })
            .await
            .map_err(|_| "reading the photo failed".to_string())??
    } else {
        bytes.to_vec()
    };
    t.preprocess_ms = started.elapsed().as_millis() as u64;
    let started = Instant::now();
    let text = ocr::tesseract(&cfg.tesseract, &input, cfg.psm, cfg.ocr_timeout).await?;
    t.ocr_ms = started.elapsed().as_millis() as u64;
    Ok((text, t))
}

// ---------------------------------------------------------------------------
// The proposal.
// ---------------------------------------------------------------------------

/// Parsed + model-assisted lines, what the model said about each, and how the model step went.
pub struct Reading {
    pub parsed: Parsed,
    /// Per line: a name the model suggested, and whether the model added the line.
    pub notes: Vec<Note>,
    pub model: &'static str,
    pub model_arith_off: Vec<bool>,
}

#[derive(Clone, Default)]
pub struct Note {
    pub suggested: Option<String>,
    pub added: bool,
}

fn overlap(a: &str, b: &str) -> f64 {
    let (wa, wb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let n = wa.iter().filter(|w| wb.contains(w)).count() as f64;
    n / wa.len().max(wb.len()).max(1) as f64
}

/// Add what the validated model answer knows to the deterministic reading: a missing store, date or total, a repaired
/// name (a suggestion only) and a line the parser missed (price and words both found on the paper).
pub fn merge(parsed: &mut Parsed, c: &Checked) -> (Vec<Note>, Vec<bool>) {
    if parsed.retailer.is_none() {
        parsed.retailer = c.retailer.clone();
    }
    if parsed.when.is_none() {
        parsed.when = c.date.map(|d| When::Local(d.and_time(NaiveTime::from_hms_opt(12, 0, 0).expect("noon"))));
    }
    if parsed.total_cents.is_none() {
        parsed.total_cents = c.total_cents;
    }
    if parsed.subtotal_cents.is_none() {
        parsed.subtotal_cents = c.subtotal_cents;
    }
    let mut notes = vec![Note::default(); parsed.lines.len()];
    let mut arith = vec![false; parsed.lines.len()];
    let mut used = vec![false; parsed.lines.len()];
    for m in &c.lines {
        let mk = receipts::name_key(&m.name);
        let found = (0..parsed.lines.len())
            .filter(|i| !used[*i] && m.total_cents.is_some() && parsed.lines[*i].price_cents == m.total_cents)
            .max_by(|a, b| overlap(&receipts::name_key(&parsed.lines[*a].name), &mk).total_cmp(&overlap(&receipts::name_key(&parsed.lines[*b].name), &mk)));
        match found {
            Some(i) => {
                used[i] = true;
                arith[i] = m.arithmetic_off;
                if receipts::name_key(&parsed.lines[i].name) != mk {
                    notes[i].suggested = Some(m.name.clone());
                }
            }
            None => {
                let Some(total) = m.total_cents else { continue };
                parsed.lines.push(Line {
                    raw: if m.text.is_empty() { m.name.clone() } else { m.text.clone() },
                    name: m.name.clone(),
                    quantity: m.quantity.unwrap_or(1),
                    size: String::new(),
                    price_cents: Some(total),
                    code: None,
                    kroger_upc: false,
                });
                notes.push(Note { suggested: None, added: true });
                arith.push(m.arithmetic_off);
                used.push(true);
            }
        }
    }
    (notes, arith)
}

fn needs_help(p: &Parsed) -> bool {
    p.lines.is_empty() || p.retailer.is_none() || p.when.is_none() || p.lines.iter().any(|l| l.price_cents.is_none()) || arithmetic(p) == "off"
}

/// "ok" when the line prices add up to the printed subtotal (before or after discounts), "off" when they do not,
/// "unknown" when there is nothing to compare with.
pub fn arithmetic(p: &Parsed) -> &'static str {
    let sum: i64 = p.lines.iter().filter_map(|l| l.price_cents).sum();
    match p.subtotal_cents {
        Some(s) if s == sum || s == sum - p.discount_cents => "ok",
        Some(_) => "off",
        None => "unknown",
    }
}

/// Run the optional model step per policy. Never fails: the worst case is the deterministic reading.
pub async fn read_with_model(cfg: &ScanCfg, text: &str, request_id: Uuid, policy: Policy) -> (Reading, Option<u64>) {
    let mut parsed = receipts::parse_text(text);
    let (Some(jobs), true) = (cfg.jobs.as_ref(), policy != Policy::Off) else {
        let n = parsed.lines.len();
        return (Reading { parsed, notes: vec![Note::default(); n], model: "off", model_arith_off: vec![false; n] }, None);
    };
    if policy == Policy::Auto && !needs_help(&parsed) {
        let n = parsed.lines.len();
        return (Reading { parsed, notes: vec![Note::default(); n], model: "skipped", model_arith_off: vec![false; n] }, None);
    }
    let started = Instant::now();
    let answer = jobs.receipt_extract(text, request_id, cfg.model_wait).await;
    let ms = started.elapsed().as_millis() as u64;
    match answer {
        Ok(v) => {
            let checked = crate::jobs::validate(&v, text);
            let (notes, arith) = merge(&mut parsed, &checked);
            (Reading { parsed, notes, model: "used", model_arith_off: arith }, Some(ms))
        }
        Err(e) => {
            // Content-free reason for the log; the household sees the deterministic reading either way (model = "failed").
            match &e {
                JobError::Failed(why) => eprintln!("receipts: the job runner failed: {why}"),
                JobError::NoApprovedModel => eprintln!("receipts: the job runner has no approved model for receipts; deterministic reading kept"),
                JobError::Held(why) => eprintln!("receipts: the job runner kept the job on hold ({why}) past our wait; cancelled, deterministic reading kept"),
                JobError::Busy => eprintln!("receipts: the job runner queue is full; deterministic reading kept"),
                JobError::TooSlow | JobError::Unavailable => {}
            }
            let n = parsed.lines.len();
            (Reading { parsed, notes: vec![Note::default(); n], model: "failed", model_arith_off: vec![false; n] }, Some(ms))
        }
    }
}

/// The proposal a person checks: the reading with every line matched against the catalog by the same rules as a text
/// receipt (`receipts::decide`). A model-suggested name can only offer a match, never make it certain.
pub async fn proposal(db: &PgPool, reading: &Reading, tz: &str) -> AppResult<Value> {
    let p = &reading.parsed;
    let mut conn = db.acquire().await?;
    let items = receipts::all_items(&mut conn).await?;
    let retailer = p.retailer.clone().or_else(|| p.store_guess.clone());
    let mut lines = vec![];
    let mut sum = 0i64;
    for (i, l) in p.lines.iter().enumerate() {
        let x = Prepared::new(retailer.as_deref().unwrap_or("unknown"), l.clone());
        let note = reading.notes.get(i).cloned().unwrap_or_default();
        let mut flags: Vec<&str> = vec![];
        let (mut item, mut certain, mut how, mut candidates, mut ignored) = (None::<(Uuid, String)>, false, "", vec![], false);
        match receipts::decide(&mut conn, retailer.as_deref().unwrap_or("unknown"), &x, &items).await? {
            receipts::Decision::Item(id, h) => {
                let name = items.iter().find(|r| r.0 == id).map(|r| r.1.clone()).unwrap_or_default();
                item = Some((id, name));
                certain = true;
                how = h;
            }
            receipts::Decision::Ignore => ignored = true,
            receipts::Decision::Ask(c) => {
                candidates = c;
                if let Some(s) = &note.suggested {
                    let key = receipts::name_key(s);
                    if let Some(r) = crate::names::variants(&key).iter().find_map(|k| items.iter().find(|r| r.2 == *k)) {
                        item = Some((r.0, r.1.clone()));
                        how = "name";
                        flags.push("model");
                    }
                }
            }
        }
        if note.suggested.is_some() && !flags.contains(&"model") {
            flags.push("model");
        }
        if note.added {
            flags.push("model");
        }
        if l.price_cents.is_none() {
            flags.push("price");
        }
        if reading.model_arith_off.get(i).copied().unwrap_or(false) {
            flags.push("arithmetic");
        }
        flags.dedup();
        // A line only the model found, or one whose sum the model could not make add up, is never pre-answered: a person looks.
        if note.added || flags.contains(&"arithmetic") {
            certain = false;
        }
        sum += l.price_cents.unwrap_or(0);
        let on_list: Option<String> = match &item {
            Some((id, _)) => {
                sqlx::query_scalar(
                    "SELECT l.name FROM list_entries e JOIN lists l ON l.id = e.list_id WHERE e.item_id = $1 AND NOT e.checked ORDER BY e.added_at LIMIT 1",
                )
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?
            }
            None => None,
        };
        let cand: Vec<Value> = candidates.iter().filter_map(|c| items.iter().find(|r| r.0 == *c)).map(|r| json!({ "id": r.0, "name": r.1 })).collect();
        lines.push(json!({
            "n": i + 1, "raw": l.raw, "name": l.name, "quantity": l.quantity, "size": l.size, "priceCents": l.price_cents, "code": l.code,
            "item": item.as_ref().map(|(id, name)| json!({ "id": id, "name": name, "how": how })),
            "certain": certain, "candidates": cand, "flags": flags,
            "onList": on_list.map(|l| json!({ "list": l })), "ignored": ignored,
        }));
    }
    let (day, time) = match &p.when {
        Some(When::Local(n)) => (Some(n.date()), (n.time() != NaiveTime::from_hms_opt(12, 0, 0).expect("noon")).then(|| n.time().format("%H:%M").to_string())),
        Some(When::Utc(t)) => (Some(t.date_naive()), Some(t.format("%H:%M").to_string())),
        None => (None, None),
    };
    let _ = tz;
    let date_check = match day {
        None => "missing",
        Some(d) if d > Utc::now().date_naive() + Span::days(1) => "odd",
        Some(_) => "ok",
    };
    let same = match (&retailer, day) {
        (Some(r), Some(d)) => same_trip(&mut conn, r, d, p.total_cents, &p.lines).await?,
        _ => None,
    };
    Ok(json!({
        "retailer": retailer, "retailerName": retailer.as_deref().map(display_store), "purchasedAt": day.map(|d| d.to_string()), "time": time,
        "receiptId": p.id, "totalCents": p.total_cents, "subtotalCents": p.subtotal_cents, "sumCents": sum,
        "checks": { "store": if p.retailer.is_some() { "ok" } else if retailer.is_some() { "guess" } else { "missing" }, "date": date_check, "arithmetic": arithmetic(p) },
        "model": reading.model, "sameTrip": same, "lines": lines,
    }))
}

fn display_store(key: &str) -> String {
    match key {
        "fred_meyer" => "Fred Meyer".into(),
        "costco" => "Costco".into(),
        "target" => "Target".into(),
        k => {
            let w = k.replace('_', " ");
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// A receipt already logged that looks like this trip: same store, within a day, and the same total or most prices in common.
async fn same_trip(conn: &mut sqlx::PgConnection, retailer: &str, day: NaiveDate, total: Option<i64>, lines: &[Line]) -> AppResult<Option<Value>> {
    let prices: Vec<i32> = lines.iter().filter_map(|l| l.price_cents).filter_map(|c| i32::try_from(c).ok()).collect();
    let row: Option<(Uuid, chrono::DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT r.id, r.purchased_at, (SELECT count(*) FROM receipt_lines l WHERE l.receipt_id = r.id)
           FROM receipts r
          WHERE r.retailer = $1 AND COALESCE(r.day, r.purchased_at::date) BETWEEN $2::date - 1 AND $2::date + 1
            AND (($3::int IS NOT NULL AND r.total_cents = $3)
              OR (SELECT count(*) FROM receipt_lines l WHERE l.receipt_id = r.id AND l.price_cents = ANY($4)) >= greatest(2, ceil(0.6 * $5::float8)))
          ORDER BY r.purchased_at DESC LIMIT 1",
    )
    .bind(retailer)
    .bind(day.to_string())
    .bind(total.and_then(|t| i32::try_from(t).ok()))
    .bind(&prices)
    .bind(prices.len() as f64)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|(id, at, n)| json!({ "receiptId": id, "retailer": retailer, "purchasedAt": at, "lines": n })))
}

// ---------------------------------------------------------------------------
// The scan's life.
// ---------------------------------------------------------------------------

fn step(state: &str) -> &'static str {
    match state {
        "queued" => "Waiting",
        "reading" => "Reading the photo",
        "extracting" => "Sorting the lines",
        "ready" | "confirmed" => "Ready to check",
        "failed" => "Couldn't read it",
        _ => "Discarded",
    }
}

type ScanRow = (Uuid, String, Option<String>, Option<Uuid>, Option<Value>, chrono::DateTime<Utc>);

fn view(r: ScanRow) -> Value {
    let (id, state, error, receipt, proposal, at) = r;
    json!({ "id": id, "state": state, "step": step(&state), "createdAt": at, "error": error, "receiptId": receipt,
            "proposal": if matches!(state.as_str(), "ready" | "confirmed") { proposal } else { None } })
}

const SCAN_COLS: &str = "id, state, error, receipt_id, proposal, created_at";

/// Move a scan on to its next reading step. Only while it is still being read: a scan someone discarded meanwhile
/// stays discarded (false, and the reading stops).
async fn set_state(db: &PgPool, id: Uuid, state: &str) -> bool {
    sqlx::query("UPDATE receipt_scans SET state = $2, updated_at = now() WHERE id = $1 AND state IN ('queued', 'reading', 'extracting')")
        .bind(id)
        .bind(state)
        .execute(db)
        .await
        .is_ok_and(|r| r.rows_affected() == 1)
}

/// Start (or restart) the reading: counts the try. False when the scan is no longer waiting to be read.
async fn begin(db: &PgPool, id: Uuid) -> bool {
    sqlx::query("UPDATE receipt_scans SET state = 'reading', attempts = attempts + 1, updated_at = now() WHERE id = $1 AND state IN ('queued', 'reading', 'extracting')")
        .bind(id)
        .execute(db)
        .await
        .is_ok_and(|r| r.rows_affected() == 1)
}

/// Mark a scan failed, unless it was discarded (or already finished) meanwhile.
async fn fail(db: &PgPool, id: Uuid, why: &str) {
    let _ =
        sqlx::query("UPDATE receipt_scans SET state = 'failed', error = $2, updated_at = now() WHERE id = $1 AND state IN ('queued', 'reading', 'extracting')")
            .bind(id)
            .bind(why)
            .execute(db)
            .await;
}

fn image_file(dir: &FsPath, id: Uuid, ext: &str) -> PathBuf {
    dir.join(format!("{id}.{ext}"))
}

/// Read one stored photo and leave a proposal (or a failure) behind. Runs in the background.
pub async fn process(db: PgPool, cfg: Arc<ScanCfg>, tz: String, id: Uuid) {
    let path: Option<String> = sqlx::query_scalar("SELECT image_path FROM receipt_scans WHERE id = $1 AND state IN ('queued', 'reading', 'extracting')")
        .bind(id)
        .fetch_optional(&db)
        .await
        .ok()
        .flatten()
        .flatten();
    let Some(path) = path else { return };
    if !begin(&db, id).await {
        return;
    }
    let Ok(bytes) = std::fs::read(&path) else { return fail(&db, id, "The photo is gone. Take it again.").await };
    let (text, mut t) = match read_text(&cfg, &bytes).await {
        Ok(x) => x,
        Err(e) => {
            eprintln!("receipts: scan {id}: {e}");
            return fail(&db, id, "Couldn't read that photo. Try a flatter, brighter one.").await;
        }
    };
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 20 {
        return fail(&db, id, "Couldn't find any text. Try a flatter, brighter photo.").await;
    }
    if !set_state(&db, id, "extracting").await {
        return;
    }
    let started = Instant::now();
    let (reading, model_ms) = read_with_model(&cfg, &text, id, cfg.policy).await;
    t.parse_ms = started.elapsed().as_millis() as u64 - model_ms.unwrap_or(0).min(started.elapsed().as_millis() as u64);
    if reading.parsed.lines.is_empty() {
        let _ = sqlx::query("UPDATE receipt_scans SET ocr_text = $2, ocr_ms = $3 WHERE id = $1 AND state = 'extracting'")
            .bind(id)
            .bind(&text)
            .bind(t.ocr_ms as i32)
            .execute(&db)
            .await;
        return fail(&db, id, "Couldn't find any items on that receipt.").await;
    }
    let prop = match proposal(&db, &reading, &tz).await {
        Ok(p) => p,
        Err(_) => return fail(&db, id, "Something went wrong. Try again.").await,
    };
    let _ = sqlx::query(
        "UPDATE receipt_scans SET state = 'ready', error = NULL, ocr_text = $2, ocr_ms = $3, parse_ms = $4, model_ms = $5, model_state = $6, proposal = $7, updated_at = now()
          WHERE id = $1 AND state = 'extracting'",
    )
    .bind(id)
    .bind(&text)
    .bind(t.ocr_ms as i32)
    .bind(t.parse_ms as i32)
    .bind(model_ms.map(|m| m as i32))
    .bind(reading.model)
    .bind(&prop)
    .execute(&db)
    .await;
}

/// Scans left half-done by a restart are started again; ones whose photo is gone fail. A scan that was already started
/// `MAX_TRIES` times without finishing (the process died each time) is not started again: it fails with a sentence, stays
/// in the list and can be discarded, so one bad photo cannot keep the server in a crash loop.
pub async fn resume(db: PgPool, cfg: Arc<ScanCfg>, tz: String) {
    let rows: Vec<(Uuid, i32)> =
        sqlx::query_as("SELECT id, attempts FROM receipt_scans WHERE state IN ('queued', 'reading', 'extracting') ORDER BY created_at")
            .fetch_all(&db)
            .await
            .unwrap_or_default();
    for (id, tries) in rows {
        if tries >= MAX_TRIES {
            eprintln!("receipts: scan {id} stopped the reading {tries} times; giving up on it");
            fail(&db, id, "That photo kept stopping the reading, so it was set aside; discard it and take it again.").await;
            continue;
        }
        tokio::spawn(process(db.clone(), cfg.clone(), tz.clone(), id));
    }
}

fn delete_file(path: &Option<String>) {
    if let Some(p) = path {
        let _ = std::fs::remove_file(p);
    }
}

/// Remove photos (and readings) past retention. Safe to run any time.
pub async fn sweep(db: &PgPool) -> AppResult<u64> {
    let rows: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, image_path FROM receipt_scans
          WHERE state NOT IN ('confirmed', 'discarded')
            AND ((state = 'failed' AND updated_at < now() - interval '1 day') OR created_at < now() - ($1 || ' days')::interval)",
    )
    .bind(KEEP_DAYS.to_string())
    .fetch_all(db)
    .await?;
    for (id, path) in &rows {
        delete_file(path);
        sqlx::query("UPDATE receipt_scans SET state = 'discarded', image_path = NULL, image_deleted_at = now(), ocr_text = NULL, proposal = NULL, updated_at = now() WHERE id = $1 AND state <> 'confirmed'")
            .bind(id)
            .execute(db)
            .await?;
    }
    // Confirmed scans must not keep a photo either (a crash between commit and delete).
    let left: Vec<(Uuid, Option<String>)> =
        sqlx::query_as("SELECT id, image_path FROM receipt_scans WHERE state IN ('confirmed', 'discarded') AND image_path IS NOT NULL").fetch_all(db).await?;
    for (id, path) in &left {
        delete_file(path);
        sqlx::query("UPDATE receipt_scans SET image_path = NULL, image_deleted_at = now() WHERE id = $1").bind(id).execute(db).await?;
    }
    Ok((rows.len() + left.len()) as u64)
}

/// Hourly retention sweep.
pub fn spawn_sweeper(db: PgPool) {
    tokio::spawn(async move {
        loop {
            if let Err(e) = sweep(&db).await {
                eprintln!("receipts: sweep failed: {e:?}");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

// ---------------------------------------------------------------------------
// Routes.
// ---------------------------------------------------------------------------

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/receipts/capture", get(capture))
        .route("/api/v1/receipts/items", get(items))
        .route("/api/v1/receipts/scans", get(scans))
        .route("/api/v1/receipts/scans/{id}", put(upload).layer(DefaultBodyLimit::max(MAX_BYTES + 1024)).get(one))
        .route("/api/v1/receipts/scans/{id}/confirm", post(confirm))
        .route("/api/v1/receipts/scans/{id}/discard", post(discard))
}

async fn capture(State(app): State<App>) -> Json<Value> {
    let problem = app.scan.problem().await;
    Json(json!({ "enabled": problem.is_none(), "reason": problem, "maxBytes": MAX_BYTES }))
}

#[derive(Deserialize)]
struct Q {
    q: Option<String>,
}

async fn items(State(app): State<App>, Query(q): Query<Q>) -> AppResult<Json<Value>> {
    let found = store::search_items(&app.db, q.q.as_deref().unwrap_or("")).await?;
    Ok(Json(json!({ "items": found.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>() })))
}

async fn scans(State(app): State<App>) -> AppResult<Json<Value>> {
    let rows: Vec<ScanRow> = sqlx::query_as(&format!(
        "SELECT {SCAN_COLS} FROM receipt_scans
          WHERE state NOT IN ('confirmed', 'discarded') OR (state = 'confirmed' AND updated_at > now() - interval '1 day')
          ORDER BY created_at DESC LIMIT 30"
    ))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({ "scans": rows.into_iter().map(view).collect::<Vec<_>>() })))
}

async fn one(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let r: ScanRow = sqlx::query_as(&format!("SELECT {SCAN_COLS} FROM receipt_scans WHERE id = $1 AND state <> 'discarded'"))
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(AppError::NotFound("no such scan"))?;
    Ok(Json(view(r)))
}

fn refuse(status: StatusCode, detail: &str) -> Response {
    (status, Json(json!({ "detail": detail }))).into_response()
}

/// Idempotent by id: the phone made it when the photo was taken, so a retry after a lost answer reads nothing twice.
async fn upload(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, body: Bytes) -> Response {
    if let Some(why) = app.scan.problem().await {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, &format!("receipt photos are off here ({why})"));
    }
    let Some(dir) = app.scan.dir.clone() else { return refuse(StatusCode::SERVICE_UNAVAILABLE, "receipt photos are off here") };
    if body.len() > MAX_BYTES {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "that photo is too big");
    }
    let existing: Result<Option<ScanRow>, _> =
        sqlx::query_as(&format!("SELECT {SCAN_COLS} FROM receipt_scans WHERE id = $1")).bind(id).fetch_optional(&app.db).await;
    match existing {
        Ok(Some(r)) => return Json(view(r)).into_response(),
        Ok(None) => {}
        Err(e) => return AppError::from(e).into_response(),
    }
    let Some(ext) = ocr::sniff(&body) else { return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "that is not a JPEG or PNG picture") };
    // Only the picture is kept: no EXIF/GPS, no text chunks (the phone strips them, but this API is open to any client).
    let Some(body) = ocr::strip_metadata(&body).map(Bytes::from) else { return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "that picture is damaged") };
    let path = image_file(&dir, id, ext);
    if std::fs::write(&path, &body).is_err() {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "could not keep the photo");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    let who = crate::who(&headers);
    let made = sqlx::query(
        "INSERT INTO receipt_scans (id, state, image_path, image_bytes, image_sha256, created_by) VALUES ($1, 'queued', $2, $3, encode(sha256($4), 'hex'), $5) ON CONFLICT (id) DO NOTHING",
    )
    .bind(id)
    .bind(path.to_string_lossy().to_string())
    .bind(body.len() as i32)
    .bind(body.to_vec())
    .bind(&who)
    .execute(&app.db)
    .await;
    match made {
        Ok(r) if r.rows_affected() == 1 => {
            tokio::spawn(process(app.db.clone(), app.scan.clone(), app.cfg.tz.clone(), id));
            (StatusCode::ACCEPTED, Json(json!({ "id": id, "state": "queued" }))).into_response()
        }
        Ok(_) => {
            // A twin upload won the race: its file is the same photo; ours is the same name, so it was just overwritten identically.
            match sqlx::query_as::<_, ScanRow>(&format!("SELECT {SCAN_COLS} FROM receipt_scans WHERE id = $1")).bind(id).fetch_one(&app.db).await {
                Ok(r) => Json(view(r)).into_response(),
                Err(e) => AppError::from(e).into_response(),
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            AppError::from(e).into_response()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmBody {
    retailer: Option<String>,
    purchased_at: Option<String>,
    time: Option<String>,
    total_cents: Option<i64>,
    #[serde(default)]
    lines: Vec<ConfirmLine>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmLine {
    n: usize,
    action: String,
    item_id: Option<Uuid>,
    item_name: Option<String>,
    name: Option<String>,
    quantity: Option<i32>,
    price_cents: Option<Option<i64>>,
    remember: Option<bool>,
}

async fn confirm(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<ConfirmBody>) -> AppResult<Json<Value>> {
    let who = crate::who(&headers);
    let row: (String, Option<Value>, Option<Uuid>, Option<String>) =
        sqlx::query_as("SELECT state, proposal, receipt_id, image_path FROM receipt_scans WHERE id = $1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or(AppError::NotFound("no such scan"))?;
    let (state, prop, done, image) = row;
    match state.as_str() {
        "confirmed" => {
            let rid = done.ok_or(AppError::Conflict("already confirmed"))?;
            let mut v = result_of(&app.db, rid, 0).await?;
            v["duplicate"] = json!(true);
            return Ok(Json(v));
        }
        "ready" => {}
        "discarded" => return Err(AppError::Conflict("that scan was discarded")),
        _ => return Err(AppError::Conflict("that scan is not ready yet")),
    }
    let prop = prop.ok_or(AppError::NotFound("no reading to confirm"))?;
    let retailer = body
        .retailer
        .as_deref()
        .or(prop["retailer"].as_str())
        .and_then(receipts::retailer_key)
        .ok_or(AppError::Invalid("couldn't tell the store: send retailer"))?;
    let day = body
        .purchased_at
        .as_deref()
        .or(prop["purchasedAt"].as_str())
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
        .ok_or(AppError::Invalid("couldn't find the date: send purchasedAt"))?;
    let time = body
        .time
        .as_deref()
        .or(prop["time"].as_str())
        .and_then(|t| NaiveTime::parse_from_str(t.trim(), "%H:%M").ok())
        .unwrap_or_else(|| NaiveTime::from_hms_opt(12, 0, 0).expect("noon"));
    let lines = prop["lines"].as_array().cloned().unwrap_or_default();
    let mut parsed = Parsed {
        retailer: Some(retailer.clone()),
        id: prop["receiptId"].as_str().map(str::to_string),
        when: Some(When::Local(day.and_time(time))),
        total_cents: body.total_cents.or(prop["totalCents"].as_i64()),
        ..Parsed::default()
    };
    let mut forced: Vec<Option<Forced>> = vec![];
    let mut created = 0;
    for l in &lines {
        let n = l["n"].as_u64().unwrap_or(0) as usize;
        let ans = body.lines.iter().find(|a| a.n == n);
        let name = ans
            .and_then(|a| a.name.clone())
            .filter(|s| !s.trim().is_empty() && s.chars().count() <= 120)
            .unwrap_or_else(|| l["name"].as_str().unwrap_or("").to_string());
        let quantity = ans.and_then(|a| a.quantity).filter(|q| (1..=99).contains(q)).unwrap_or_else(|| l["quantity"].as_i64().unwrap_or(1) as i32);
        let price = match ans.and_then(|a| a.price_cents) {
            Some(p) => p.filter(|c| *c > 0 && *c <= 10_000_000),
            None => l["priceCents"].as_i64(),
        };
        let size = l["size"].as_str().unwrap_or("").to_string();
        let raw = l["raw"].as_str().unwrap_or("").to_string();
        let code = l["code"].as_str().map(str::to_string);
        let kroger_upc = false;
        if name.trim().is_empty() {
            continue;
        }
        parsed.lines.push(Line { raw, name, quantity, size, price_cents: price, code, kroger_upc });
        let remember = ans.and_then(|a| a.remember).unwrap_or(false);
        forced.push(Some(match ans.map(|a| a.action.as_str()) {
            Some("item") => Forced { pick: Pick::Item(ans.and_then(|a| a.item_id).ok_or(AppError::Invalid("item needs an itemId"))?), remember },
            Some("new") => {
                let nm = ans.and_then(|a| a.item_name.clone()).filter(|s| !s.trim().is_empty()).ok_or(AppError::Invalid("new needs an itemName"))?;
                created += 1;
                Forced { pick: Pick::New(nm), remember }
            }
            // "ignore", and a line nobody answered: nothing is bought, nothing is remembered unless asked.
            Some("ignore") => Forced { pick: Pick::Ignore, remember },
            _ => Forced { pick: Pick::Ignore, remember: false },
        }));
    }
    if parsed.lines.is_empty() {
        return Err(AppError::Invalid("no item lines found"));
    }
    let report =
        receipts::ingest_one(&app.db, &retailer, "photo", parsed.when.clone().expect("set above"), parsed, &who, &app.cfg.tz, &forced, Some(id)).await?;
    let rid: Uuid = serde_json::from_value(report["id"].clone()).map_err(|_| AppError::Invalid("no receipt"))?;
    let duplicate = report["duplicate"] == true;
    // The photo goes as soon as the person has confirmed (the OCR text went with the receipt; the proposal stays, undo needs it).
    delete_file(&image);
    sqlx::query("UPDATE receipt_scans SET image_path = NULL, image_deleted_at = now() WHERE id = $1").bind(id).execute(&app.db).await?;
    let mut v = result_of(&app.db, rid, if duplicate { 0 } else { created }).await?;
    v["duplicate"] = json!(duplicate);
    Ok(Json(v))
}

/// The confirm answer for a receipt: counts, and the names of what was ticked off and what is now stocked.
async fn result_of(db: &PgPool, receipt: Uuid, created: i64) -> AppResult<Value> {
    type Row = (i32, String, Option<Uuid>, Option<String>, Option<Uuid>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT l.line_no, l.status, l.item_id, i.name, l.entry_id FROM receipt_lines l LEFT JOIN items i ON i.id = l.item_id WHERE l.receipt_id = $1 ORDER BY l.line_no",
    )
    .bind(receipt)
    .fetch_all(db)
    .await?;
    let count = |s: &str| rows.iter().filter(|r| r.1 == s).count();
    let names = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).filter_map(|r| r.3.clone()).collect::<Vec<_>>();
    Ok(json!({
        "receiptId": receipt, "duplicate": false,
        "counts": { "bought": count("bought"), "covered": count("covered"), "ignored": count("ignored"), "created": created },
        "ticked": names(&|r| r.4.is_some()),
        "stocked": names(&|r| r.1 == "bought"),
        "lines": rows.iter().map(|r| json!({ "n": r.0, "status": r.1, "item": r.2.map(|id| json!({ "id": id, "name": r.3 })) })).collect::<Vec<_>>(),
    }))
}

async fn discard(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let row: (String, Option<String>) = sqlx::query_as("SELECT state, image_path FROM receipt_scans WHERE id = $1")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(AppError::NotFound("no such scan"))?;
    if row.0 == "confirmed" {
        return Err(AppError::Conflict("already confirmed: undo the receipt instead"));
    }
    let gone = sqlx::query("UPDATE receipt_scans SET state = 'discarded', image_path = NULL, image_deleted_at = now(), ocr_text = NULL, proposal = NULL, updated_at = now() WHERE id = $1 AND state <> 'confirmed'")
        .bind(id)
        .execute(&app.db)
        .await?
        .rows_affected();
    if gone == 0 {
        // Confirmed on another phone since we looked.
        return Err(AppError::Conflict("already confirmed: undo the receipt instead"));
    }
    delete_file(&row.1);
    Ok(Json(json!({ "discarded": true })))
}
