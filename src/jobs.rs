//! The optional local job runner (`kern-jobs`, RULES2 "Shared contracts"): Kitchen Brain sends a receipt's OCR text,
//! waits a little, and uses the answer only after checking every field against the OCR text itself. The runner is
//! never required: absent, slow, suspended, failed or wrong, the deterministic reading stands.
//!
//! The model is never the matcher and never the judge of a date or a price: its lines are accepted only when they can be
//! found in the OCR text (the words, and the price as a printed price token), the arithmetic holds and the date is one
//! the paper prints. A name the model repairs is a suggestion with a "model" flag, never a certain match.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{Duration as Span, NaiveDate, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::receipts::{dates_of_text, name_key, retailer_key};

#[derive(Clone)]
pub struct Jobs {
    base: String,
    token: String,
    http: reqwest::Client,
}

#[derive(Debug, PartialEq)]
pub enum JobError {
    /// Could not reach it, or it refused us (no token, wrong token, 5xx, a job that vanished).
    Unavailable,
    /// kern-jobs said its queue is full (503). We do not queue behind it: the deterministic reading stands.
    Busy,
    /// 422 `no_approved_model` (or a job that ended that way): no local model is approved for receipts, so there is
    /// nothing to wait for and nothing to retry. Asked once per scan, never again for it.
    NoApprovedModel,
    /// Not finished in the time we may wait while the job was paused or held back (voice, quiet period, window, memory,
    /// backoff...): cancelled. The payload is kern-jobs' own reason (`voice`, `window`, ...).
    Held(String),
    /// Not finished in the time we may wait (the model was running, just too long): cancelled.
    TooSlow,
    /// The job ended without an answer, or kern-jobs said something outside its contract. The text is for the log only.
    Failed(String),
}

/// What one look at a job (`GET /v1/jobs/{id}`) means for us. Pure, so the contract test can feed it every state, wait
/// reason and error code that kern-jobs documents (tests/jobs_contract.rs).
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Finished with a result object.
    Done(Value),
    /// Not finished yet. `Some(reason)` when kern-jobs is holding it on purpose (suspended for a voice turn, or queued
    /// with a `waiting` reason): that time counts against our own wait, it is never a reason to ask again.
    Pending(Option<String>),
    /// Finished without a usable answer, or can never run: stop now (and cancel what is still open).
    Stop(JobError),
}

/// Queued-job `waiting` reasons after which the job will not run by itself, however long we wait: its model is not
/// approved (the registry changed after it queued) or its file failed verification.
const HOPELESS: [&str; 2] = ["no_approved_model", "model_unhealthy"];

pub fn classify(v: &Value) -> Step {
    match v["state"].as_str() {
        Some("done") => {
            if v["result"].is_object() {
                Step::Done(v["result"].clone())
            } else {
                Step::Stop(JobError::Failed("no result".into()))
            }
        }
        Some("failed") | Some("cancelled") => match v["errorCode"].as_str() {
            Some("no_approved_model") => Step::Stop(JobError::NoApprovedModel),
            code => {
                let why: String = v["error"].as_str().unwrap_or("failed").chars().take(120).collect();
                Step::Stop(JobError::Failed(match code {
                    Some(c) => format!("{c}: {why}"),
                    None => why,
                }))
            }
        },
        // "suspended" means the runner paused the model because someone is talking to the house: the job carries on
        // when the voice turn ends, so it is still pending (only our own wait limit gives up).
        Some("suspended") => Step::Pending(Some("voice".into())),
        Some("queued") => match v["waiting"].as_str() {
            Some("no_approved_model") => Step::Stop(JobError::NoApprovedModel),
            Some(r) if HOPELESS.contains(&r) => Step::Stop(JobError::Failed(format!("waiting: {r}"))),
            None | Some("queue") => Step::Pending(None),
            Some(r) => Step::Pending(Some(r.chars().take(32).collect())),
        },
        Some("running") => Step::Pending(None),
        _ => Step::Stop(JobError::Failed("unexpected job state".into())),
    }
}

/// The body of `POST /v1/jobs`: exactly these four keys. Never `owner` (only Kern core sets it) and never `priority`
/// or `limits`: KB is the runner's plain caller (docs/s3b/scheduler.md: "Kitchen Brain's jobs have no owner").
pub fn request_body(text: &str, request_id: Uuid, wait: Duration) -> Value {
    json!({ "kind": "receipt_extract", "requestId": request_id, "input": { "text": text },
            "deadlineSecs": wait.as_secs().max(Jobs::MIN_DEADLINE_SECS) })
}

impl Jobs {
    /// `KERN_JOBS_URL` (e.g. http://127.0.0.1:8710) and `KERN_JOBS_TOKEN_FILE`. Either missing = off.
    /// The token file is KB's own: kern-jobs knows its callers by name (`KERN_JOBS_TOKENS_FILE`, client `kb`) and a job is
    /// visible only to the client that created it, so this file must hold the `kb` token and never Kern core's
    /// (docs/jobs-credential.md). A wrong or shared token cannot be detected here; kern-jobs answers 401 and receipts take
    /// their deterministic path.
    pub fn from_env() -> Option<Jobs> {
        Jobs::from_vars(std::env::var("KERN_JOBS_URL").ok(), std::env::var("KERN_JOBS_TOKEN_FILE").ok())
    }

    /// `from_env` with the two variables passed in (tests cannot share the process environment).
    pub fn from_vars(url: Option<String>, token_file: Option<String>) -> Option<Jobs> {
        let base = url?.trim().trim_end_matches('/').to_string();
        let token = std::fs::read_to_string(token_file?).ok()?.trim().to_string();
        Jobs::new(&base, &token)
    }

    pub fn new(base: &str, token: &str) -> Option<Jobs> {
        if base.is_empty() || token.is_empty() || !(base.starts_with("http://") || base.starts_with("https://")) {
            return None;
        }
        let http = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().ok()?;
        Some(Jobs { base: base.trim_end_matches('/').to_string(), token: token.to_string(), http })
    }

    async fn get(&self, path: &str) -> Result<Value, JobError> {
        let r = self.http.get(format!("{}{path}", self.base)).bearer_auth(&self.token).send().await.map_err(|_| JobError::Unavailable)?;
        if !r.status().is_success() {
            return Err(JobError::Unavailable);
        }
        let b = r.bytes().await.map_err(|_| JobError::Unavailable)?;
        serde_json::from_slice(&b).map_err(|_| JobError::Failed("unreadable answer".into()))
    }

    /// kern-jobs refuses a deadline under a minute, so we never ask for less (our own wait may still be shorter).
    pub const MIN_DEADLINE_SECS: u64 = 60;

    /// Send the OCR text and wait up to `wait` for the result (polling once a second). The job is cancelled when it takes
    /// longer. One POST per call and no retry of any kind: a refusal, a pause or a failure ends the call with a typed
    /// error and the caller keeps the deterministic reading. Nothing here can claim a result the runner did not give.
    pub async fn receipt_extract(&self, text: &str, request_id: Uuid, wait: Duration) -> Result<Value, JobError> {
        let r = self
            .http
            .post(format!("{}/v1/jobs", self.base))
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .body(request_body(text, request_id, wait).to_string())
            .send()
            .await
            .map_err(|_| JobError::Unavailable)?;
        let status = r.status();
        if !status.is_success() {
            // 422 {"code": "no_approved_model"}: the typed "use your deterministic path" answer (s3b-jobs registry).
            if status.as_u16() == 422 {
                let body: Value = r.bytes().await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
                return Err(if body["code"] == "no_approved_model" { JobError::NoApprovedModel } else { JobError::Failed("refused (HTTP 422)".into()) });
            }
            return Err(match status.as_u16() {
                503 => JobError::Busy,
                400 | 409 | 413 => JobError::Failed(format!("kern-jobs refused the job (HTTP {})", status.as_u16())),
                _ => JobError::Unavailable,
            });
        }
        let made: Value =
            serde_json::from_slice(&r.bytes().await.map_err(|_| JobError::Unavailable)?).map_err(|_| JobError::Failed("unreadable answer".into()))?;
        let id = made["id"]
            .as_str()
            .filter(|i| i.len() <= 64 && i.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .ok_or(JobError::Failed("no job id".into()))?
            .to_string();
        let started = std::time::Instant::now();
        let mut held: Option<String>;
        loop {
            let v = match self.get(&format!("/v1/jobs/{id}")).await {
                Ok(v) => v,
                Err(e) => {
                    self.cancel(&id).await;
                    return Err(e);
                }
            };
            match classify(&v) {
                Step::Done(result) => return Ok(result),
                Step::Stop(e) => {
                    // A finished job ignores a cancel; one that is still queued but can never run is removed.
                    if !matches!(v["state"].as_str(), Some("done" | "failed" | "cancelled")) {
                        self.cancel(&id).await;
                    }
                    return Err(e);
                }
                Step::Pending(why) => held = why,
            }
            if started.elapsed() >= wait {
                self.cancel(&id).await;
                return Err(match held {
                    Some(why) => JobError::Held(why),
                    None => JobError::TooSlow,
                });
            }
            tokio::time::sleep(Duration::from_millis(1000)).await;
        }
    }

    async fn cancel(&self, id: &str) {
        let _ = self.http.delete(format!("{}/v1/jobs/{id}", self.base)).bearer_auth(&self.token).send().await;
    }
}

/// One line the model gave, after every check.
#[derive(Debug, Clone, PartialEq)]
pub struct MLine {
    pub text: String,
    pub name: String,
    pub quantity: Option<i32>,
    pub total_cents: Option<i64>,
    /// The quantity times the unit price did not equal the total.
    pub arithmetic_off: bool,
}

/// What survived validation.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Checked {
    pub retailer: Option<String>,
    pub date: Option<NaiveDate>,
    pub subtotal_cents: Option<i64>,
    pub total_cents: Option<i64>,
    pub lines: Vec<MLine>,
    /// Why things were dropped (for the evidence and the logs, never shown to the household).
    pub dropped: Vec<String>,
}

fn dollars_to_cents(v: &Value) -> Result<Option<i64>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => {
            let f = n.as_f64().ok_or(())?;
            let c = f * 100.0;
            if !f.is_finite() || f <= 0.0 || f > 5000.0 || (c - c.round()).abs() > 0.01 {
                return Err(());
            }
            Ok(Some(c.round() as i64))
        }
        _ => Err(()),
    }
}

/// Every price printed in the OCR text (cents), as the parser reads price tokens.
pub fn printed_prices(ocr: &str) -> HashSet<i64> {
    crate::receipts::price_tokens(ocr).into_iter().map(i64::abs).collect()
}

fn words(s: &str) -> HashSet<String> {
    name_key(s).split(' ').filter(|w| w.len() >= 2).map(str::to_string).collect()
}

/// Share of the model's words that some OCR line also has (best line).
fn trace(text: &str, ocr_lines: &[HashSet<String>]) -> f64 {
    let w = words(text);
    if w.is_empty() {
        return 0.0;
    }
    ocr_lines.iter().map(|l| w.iter().filter(|x| l.contains(*x)).count() as f64 / w.len() as f64).fold(0.0, f64::max)
}

/// Validate the runner's `receipt_extract` result against the OCR text. Never trusts a field: schema, plausibility,
/// arithmetic and "is it really printed there" for names, prices, store and date.
pub fn validate(result: &Value, ocr: &str) -> Checked {
    let mut out = Checked::default();
    let Some(obj) = result.as_object() else {
        out.dropped.push("not an object".into());
        return out;
    };
    let upper = ocr.to_uppercase();
    if let Some(m) = obj.get("merchant").and_then(Value::as_str) {
        let m = m.trim();
        let found = m.split_whitespace().filter(|w| w.len() >= 4).any(|w| upper.contains(&w.to_uppercase()));
        match retailer_key(m) {
            Some(k) if m.len() <= 60 && found => out.retailer = Some(k),
            _ => out.dropped.push(format!("merchant {m:?} not on the paper")),
        }
    }
    if let Some(d) = obj.get("purchasedAt").and_then(Value::as_str) {
        match NaiveDate::parse_from_str(d, "%Y-%m-%d") {
            Ok(day)
                if day <= Utc::now().date_naive() + Span::days(1) && day >= Utc::now().date_naive() - Span::days(800) && dates_of_text(ocr).contains(&day) =>
            {
                out.date = Some(day)
            }
            _ => out.dropped.push(format!("date {d:?} not printed")),
        }
    }
    let prices = printed_prices(ocr);
    for (key, slot) in [("subtotal", &mut out.subtotal_cents), ("total", &mut out.total_cents)] {
        match dollars_to_cents(obj.get(key).unwrap_or(&Value::Null)) {
            Ok(Some(c)) if prices.contains(&c) => *slot = Some(c),
            Ok(Some(_)) | Err(()) => out.dropped.push(format!("{key} not printed")),
            Ok(None) => {}
        }
    }
    let ocr_lines: Vec<HashSet<String>> = ocr.lines().map(words).filter(|w| !w.is_empty()).collect();
    let Some(lines) = obj.get("lines").and_then(Value::as_array) else {
        out.dropped.push("no lines".into());
        return out;
    };
    for l in lines.iter().take(crate::receipts::MAX_LINES) {
        let text = l["text"].as_str().unwrap_or("").trim();
        let name = l["name"].as_str().unwrap_or("").trim();
        if name.is_empty() || name.chars().count() > 120 || text.chars().count() > 200 || name.chars().any(char::is_control) || name_key(name).is_empty() {
            out.dropped.push("line without a usable name".into());
            continue;
        }
        let qty = match &l["qty"] {
            Value::Null => None,
            Value::Number(n) => match n.as_f64() {
                Some(q) if q.fract() == 0.0 && (1.0..=99.0).contains(&q) => Some(q as i32),
                _ => {
                    out.dropped.push(format!("{name}: odd quantity"));
                    continue;
                }
            },
            _ => {
                out.dropped.push(format!("{name}: odd quantity"));
                continue;
            }
        };
        let (unit, total) = match (dollars_to_cents(&l["unitPrice"]), dollars_to_cents(&l["total"])) {
            (Ok(u), Ok(t)) => (u, t),
            _ => {
                out.dropped.push(format!("{name}: price not usable (negative, odd or huge)"));
                continue;
            }
        };
        if trace(if text.is_empty() { name } else { text }, &ocr_lines) < 0.6 && trace(name, &ocr_lines) < 0.6 {
            out.dropped.push(format!("{name}: not found in the text"));
            continue;
        }
        let total = match total {
            Some(t) if !prices.contains(&t) => {
                out.dropped.push(format!("{name}: price {t} not printed"));
                continue;
            }
            t => t,
        };
        let arithmetic_off = matches!((qty, unit, total), (Some(q), Some(u), Some(t)) if (i64::from(q) * u - t).abs() > 1);
        out.lines.push(MLine { text: text.to_string(), name: name.to_string(), quantity: qty, total_cents: total, arithmetic_off });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const OCR: &str = "FRED MEYER\n12/14/2026 5:42 PM\nBANANAS 0.96 F\nOATLY OAT MILK 64OZ 4.99 F\nSUBTOTAL 5.95\nTOTAL 5.95\n";

    #[test]
    fn a_faithful_answer_passes() {
        let r = json!({ "merchant": "Fred Meyer", "purchasedAt": "2026-12-14", "subtotal": 5.95, "total": 5.95,
            "lines": [ { "text": "BANANAS 0.96 F", "name": "BANANAS", "qty": 1, "unitPrice": 0.96, "total": 0.96 },
                       { "text": "OATLY OAT MILK 64OZ 4.99 F", "name": "OATLY OAT MILK", "qty": null, "unitPrice": null, "total": 4.99 } ] });
        let c = validate(&r, OCR);
        assert_eq!(c.retailer.as_deref(), Some("fred_meyer"));
        assert_eq!(c.date, NaiveDate::from_ymd_opt(2026, 12, 14));
        assert_eq!((c.subtotal_cents, c.total_cents), (Some(595), Some(595)));
        assert_eq!(c.lines.len(), 2);
        assert!(c.dropped.is_empty(), "{:?}", c.dropped);
    }

    #[test]
    fn invented_things_are_dropped() {
        let r = json!({ "merchant": "Safeway", "purchasedAt": "2026-12-15", "total": 99.0,
            "lines": [ { "text": "CAVIAR", "name": "CAVIAR", "qty": 1, "unitPrice": 1.0, "total": 1.0 },
                       { "text": "BANANAS", "name": "BANANAS", "qty": 1, "unitPrice": 7.77, "total": 7.77 },
                       { "text": "BANANAS", "name": "BANANAS", "qty": 2, "unitPrice": 0.48, "total": -0.96 } ] });
        let c = validate(&r, OCR);
        assert_eq!(c.retailer, None, "a store that is not on the paper");
        assert_eq!(c.date, None, "a date that is not on the paper");
        assert_eq!(c.total_cents, None, "a total that is not printed");
        assert!(c.lines.is_empty(), "not in the text, a price nobody printed, a negative price: {:?}", c.lines);
        assert_eq!(c.dropped.len(), 6);
    }

    #[test]
    fn arithmetic_and_junk_shapes_are_flagged_or_dropped() {
        let r = json!({ "lines": [ { "text": "BANANAS 0.96", "name": "BANANAS", "qty": 3, "unitPrice": 0.96, "total": 0.96 },
                                   { "text": "x", "name": "", "total": 1.0 },
                                   { "text": "BANANAS", "name": "BANANAS", "qty": 2.5, "total": 0.96 },
                                   { "text": "BANANAS", "name": "BANANAS", "qty": "2", "total": 0.96 } ] });
        let c = validate(&r, OCR);
        assert_eq!(c.lines.len(), 1);
        assert!(c.lines[0].arithmetic_off);
        assert!(validate(&json!("nope"), OCR).lines.is_empty());
        assert!(validate(&json!({ "lines": "x" }), OCR).lines.is_empty());
    }

    /// A one-shot fake kern-jobs: answers the first request with 401 and hands back the raw request head.
    fn fake_kern_jobs() -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap();
            let _ = c.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        (url, h)
    }

    #[tokio::test]
    async fn kb_sends_the_token_from_its_own_file_and_nothing_else() {
        // generated for this test only: two clients' tokens, as kern-jobs' tokens.conf would name them
        let dir = std::env::temp_dir().join(format!("kb-jobs-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (kb_file, core_file) = (dir.join("token_kb"), dir.join("token_core"));
        std::fs::write(&kb_file, "kb-only-test-token-0123456789\n").unwrap();
        std::fs::write(&core_file, "core-only-test-token-9876543210\n").unwrap();
        let (url, server) = fake_kern_jobs();
        let kb = Jobs::from_vars(Some(url), Some(kb_file.to_string_lossy().to_string())).expect("KB's own file configures the client");
        assert_eq!(kb.token, "kb-only-test-token-0123456789", "trimmed, exactly the file it was pointed at");
        let r = kb.receipt_extract("TOTAL 1.00", Uuid::new_v4(), Duration::from_secs(5)).await;
        assert!(r.is_err(), "a 401 is never a result");
        let head = server.join().unwrap().to_lowercase();
        assert!(head.contains("authorization: bearer kb-only-test-token-0123456789"), "{head}");
        assert!(!head.contains("core-only-test-token"), "Kern core's token is never read or sent by KB");
        // off, never half-configured: no URL, no file, an unreadable file, an empty file
        let f = Some(kb_file.to_string_lossy().to_string());
        assert!(Jobs::from_vars(None, f.clone()).is_none());
        assert!(Jobs::from_vars(Some("http://127.0.0.1:1".into()), None).is_none());
        assert!(Jobs::from_vars(Some("http://127.0.0.1:1".into()), Some(dir.join("missing").to_string_lossy().to_string())).is_none());
        std::fs::write(dir.join("empty"), "  \n").unwrap();
        assert!(Jobs::from_vars(Some("http://127.0.0.1:1".into()), Some(dir.join("empty").to_string_lossy().to_string())).is_none());
        // pointing the variable at a different file changes the token with no code change (rotation / provisioning)
        let other = Jobs::from_vars(Some("http://127.0.0.1:1".into()), Some(core_file.to_string_lossy().to_string())).unwrap();
        assert_ne!(other.token, kb.token);
    }
}
