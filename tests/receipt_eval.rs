//! The receipt evaluation harness (WS3). Ignored unless asked for: it needs tesseract and the rendered images.
//!
//!   RECEIPT_EVAL_IMAGES=<dir with <profile>/<id>.jpg> RECEIPT_EVAL_OUT=<dir> [RECEIPT_EVAL_ARMS=det,model] [RECEIPT_EVAL_ONLY=fm-01,co-02]
//!   [RECEIPT_EVAL_SOURCES=<dir with <id>.txt>]   (reads the source text, no OCR: the parser alone)
//!   cargo test --test receipt_eval -- --ignored --nocapture
//!
//! The database holds the seed catalog (migrations) plus `catalog-extra.json`. One result file per image and arm,
//! `<out>/<arm>/<id>@<profile>.json`, in the shape `tools/receipt-eval/score.mjs` reads. OCR text is cached under
//! `<out>/ocr/` so the model arm and re-runs do not read the photos again. Nothing here writes to the inventory.

use std::path::{Path, PathBuf};
use std::time::Instant;

use kitchen_brain::scan::{self, Policy, ScanCfg};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

async fn add_catalog(pool: &PgPool) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/receipt-photos/catalog-extra.json");
    let names: Vec<String> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for n in names {
        let key = kitchen_brain::names::key(&n);
        sqlx::query("INSERT INTO items (name, name_key, aisle_id) VALUES ($1, $2, (SELECT id FROM aisles ORDER BY position LIMIT 1)) ON CONFLICT DO NOTHING")
            .bind(&n)
            .bind(&key)
            .execute(pool)
            .await
            .unwrap();
    }
}

struct Job {
    id: String,
    profile: String,
    /// The photo, or None when the source text is read directly.
    image: Option<PathBuf>,
    text_file: Option<PathBuf>,
}

fn jobs() -> Vec<Job> {
    let only: Option<Vec<String>> = env("RECEIPT_EVAL_ONLY").map(|s| s.split(',').map(str::to_string).collect());
    let keep = |id: &str| only.as_ref().is_none_or(|o| o.iter().any(|x| x == id));
    let mut out = vec![];
    if let Some(src) = env("RECEIPT_EVAL_SOURCES") {
        for e in std::fs::read_dir(&src).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "txt") {
                let id = p.file_stem().unwrap().to_string_lossy().to_string();
                if keep(&id) {
                    out.push(Job { id, profile: "source".into(), image: None, text_file: Some(p) });
                }
            }
        }
    }
    if let Some(dir) = env("RECEIPT_EVAL_IMAGES") {
        for prof in std::fs::read_dir(&dir).unwrap().flatten() {
            if !prof.path().is_dir() {
                continue;
            }
            for e in std::fs::read_dir(prof.path()).unwrap().flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jpg" || x == "png") {
                    let id = p.file_stem().unwrap().to_string_lossy().to_string();
                    if keep(&id) {
                        out.push(Job { id, profile: prof.file_name().to_string_lossy().to_string(), image: Some(p), text_file: None });
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.profile, &a.id).cmp(&(&b.profile, &b.id)));
    out
}

#[sqlx::test]
#[ignore]
async fn evaluate(pool: PgPool) {
    let out = PathBuf::from(env("RECEIPT_EVAL_OUT").expect("RECEIPT_EVAL_OUT"));
    let arms: Vec<String> = env("RECEIPT_EVAL_ARMS").unwrap_or_else(|| "det".into()).split(',').map(str::to_string).collect();
    add_catalog(&pool).await;
    let cfg = ScanCfg::from_env();
    std::fs::create_dir_all(out.join("ocr")).unwrap();
    let tz = kitchen_brain::DEFAULT_TZ;
    let all = jobs();
    eprintln!("evaluating {} images, arms {:?}", all.len(), arms);
    for (n, j) in all.iter().enumerate() {
        let key = format!("{}@{}", j.id, j.profile);
        // The reading of the paper, cached.
        let cache = out.join("ocr").join(format!("{key}.json"));
        let (text, pre_ms, ocr_ms) = if let Ok(s) = std::fs::read_to_string(&cache) {
            let v: Value = serde_json::from_str(&s).unwrap();
            (v["text"].as_str().unwrap().to_string(), v["preprocessMs"].as_u64().unwrap_or(0), v["ocrMs"].as_u64().unwrap_or(0))
        } else if let Some(f) = &j.text_file {
            (std::fs::read_to_string(f).unwrap(), 0, 0)
        } else {
            let bytes = std::fs::read(j.image.as_ref().unwrap()).unwrap();
            match scan::read_text(&cfg, &bytes).await {
                Ok((t, tm)) => {
                    std::fs::write(&cache, json!({ "text": t, "preprocessMs": tm.preprocess_ms, "ocrMs": tm.ocr_ms }).to_string()).unwrap();
                    (t, tm.preprocess_ms, tm.ocr_ms)
                }
                Err(e) => {
                    eprintln!("{key}: no reading: {e}");
                    (String::new(), 0, 0)
                }
            }
        };
        for arm in &arms {
            let policy = if arm == "model" { Policy::Always } else { Policy::Off };
            let started = Instant::now();
            let (reading, model_ms) = scan::read_with_model(&cfg, &text, Uuid::new_v4(), policy).await;
            let spent = started.elapsed().as_millis() as u64;
            let prop = scan::proposal(&pool, &reading, tz).await.unwrap();
            let lines: Vec<Value> = prop["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| {
                    json!({ "raw": l["raw"], "name": l["name"], "quantity": l["quantity"], "size": l["size"], "priceCents": l["priceCents"], "code": l["code"],
                            "item": l["item"]["name"], "how": l["item"]["how"], "certain": l["certain"] })
                })
                .collect();
            let parse_ms = if model_ms.is_some() { 0 } else { spent };
            let res = json!({ "id": j.id, "arm": arm, "profile": j.profile, "ocrText": text, "retailer": prop["retailer"], "purchasedAt": prop["purchasedAt"],
                "time": prop["time"], "totalCents": prop["totalCents"], "subtotalCents": prop["subtotalCents"], "lines": lines,
                "ms": { "preprocess": pre_ms, "ocr": ocr_ms, "parse": parse_ms, "model": model_ms }, "modelState": reading.model });
            let dir = out.join(arm);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{key}.json")), serde_json::to_string_pretty(&res).unwrap()).unwrap();
        }
        if n % 10 == 9 {
            eprintln!("{} / {}", n + 1, all.len());
        }
    }
}
