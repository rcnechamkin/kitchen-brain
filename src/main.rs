use std::env;
use std::net::SocketAddr;

use kitchen_brain::keys::KeyRing;
use kitchen_brain::{router_full, Config};
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database_url = env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?;
    let port: u16 = env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8600);
    let cfg = Config {
        default_list: env::var("DEFAULT_LIST").unwrap_or_else(|_| "Fred Meyer".into()),
        web_dir: env::var("WEB_DIR").unwrap_or_else(|_| "web/dist".into()).into(),
        api_key: env::var("BRAIN_API_KEY").ok().filter(|k| !k.trim().is_empty()),
        kern_origin: env::var("KERN_ORIGIN").ok().filter(|o| !o.trim().is_empty()),
        kroger: kitchen_brain::kroger::Settings::load(&env::var("KROGER_ENV_FILE").unwrap_or_else(|_| kitchen_brain::kroger::SECRETS_FILE.into())),
        tz: env::var("KB_TZ").ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| kitchen_brain::DEFAULT_TZ.into()),
    };
    // Optional scoped keys (src/keys.rs); the household key stays the master key.
    let spec = match env::var("BRAIN_SCOPED_KEYS_FILE").ok().filter(|p| !p.trim().is_empty()) {
        Some(p) => std::fs::read_to_string(&p).map_err(|e| format!("BRAIN_SCOPED_KEYS_FILE {p}: {}", e.kind()))?,
        None => env::var("BRAIN_SCOPED_KEYS").unwrap_or_default(),
    };
    let keys = KeyRing::parse(&spec)?;
    if !keys.is_empty() && cfg.api_key.is_none() {
        return Err("scoped keys need BRAIN_API_KEY (the household key) set as well".into());
    }
    for (name, scope) in keys.names() {
        println!("key: {name} ({scope:?})");
    }
    // Never the keys themselves.
    println!("kroger: {}", if cfg.kroger.is_some() { "on" } else { "off (no keys in secrets/kroger.env)" });
    if cfg.api_key.is_none() {
        eprintln!("warning: BRAIN_API_KEY is not set, so the API is open to anyone on the network");
    }
    if cfg.kern_origin.as_deref().is_some_and(|o| kitchen_brain::valid_origin(o).is_none()) {
        eprintln!("warning: KERN_ORIGIN must be scheme://host[:port]; the Kern tab stays off");
    }

    let db = PgPoolOptions::new().max_connections(5).connect(&database_url).await?;
    sqlx::migrate!("./migrations").run(&db).await?;
    // A bad KB_TZ would only show up on the first receipt; refuse to start instead.
    sqlx::query("SELECT now() AT TIME ZONE $1")
        .bind(&cfg.tz)
        .execute(&db)
        .await
        .map_err(|_| format!("KB_TZ {:?} is not a time zone Postgres knows (e.g. America/Los_Angeles)", cfg.tz))?;
    // Product identity from what Kroger already told us; running it again changes nothing.
    match kitchen_brain::products::backfill(&db).await {
        Ok(c) => println!("products: backfill wrote {} products, {} ids, {} item links", c.products, c.ids, c.links),
        Err(e) => eprintln!("products: backfill failed: {e}"),
    }
    if let Ok((products, ids, with_gtin, items)) = kitchen_brain::products::totals(&db).await {
        println!("products: {products} products, {ids} raw ids ({with_gtin} with a GTIN), {items} items mapped");
    }

    // Open Food Facts / FoodData Central facts for the products the household has, fetched in
    // the background a few at a time. Off unless ENRICHMENT=on (it sends product barcodes to the
    // internet); then FDC_API_KEY turns FoodData Central on. With no network, nothing changes but the facts stay absent.
    match kitchen_brain::enrich::Enricher::from_env() {
        Some(e) => {
            println!("enrichment: on (Open Food Facts{})", if e.has_fdc() { " + FoodData Central" } else { "; FoodData Central off, no key" });
            kitchen_brain::enrich::spawn(db.clone(), e);
        }
        None => println!("enrichment: off (set ENRICHMENT=on to look up product facts online)"),
    }

    // Photo receipts: finish scans a restart interrupted, and delete photos past retention.
    let scan = kitchen_brain::scan::ScanCfg::from_env();
    println!(
        "receipt photos: {}, job runner: {}",
        if scan.dir.is_some() { "on (RECEIPT_IMAGE_DIR set)" } else { "off (set RECEIPT_IMAGE_DIR)" },
        if scan.jobs.is_some() { "on" } else { "off (optional)" }
    );
    let scan = std::sync::Arc::new(scan);
    kitchen_brain::scan::spawn_sweeper(db.clone());
    tokio::spawn(kitchen_brain::scan::resume(db.clone(), scan.clone(), cfg.tz.clone()));

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("kitchen-brain listening on {addr}");
    axum::serve(listener, router_full(db, cfg, keys, scan))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
