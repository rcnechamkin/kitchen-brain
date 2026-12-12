//! All database access. The rules of the inventory live here:
//!   * putting an item on a list means we are OUT of it
//!   * checking it off in the store means it is STOCKED
//!   * saying we have it takes it off the lists
//! Every real change of state is also written to `item_events`, which is
//! what the buying-frequency and run-out numbers are computed from.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::names;

#[derive(Serialize, FromRow)]
pub struct ListSummary {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: Uuid,
    pub item_id: Uuid,
    pub name: String,
    pub quantity: i32,
    pub checked: bool,
    pub aisle: String,
    pub aisle_pos: i32,
}

#[derive(Serialize)]
pub struct ListDetail {
    pub id: Uuid,
    pub name: String,
    pub items: Vec<Entry>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Staple {
    pub id: Uuid,
    pub name: String,
    pub aisle: String,
    pub aisle_pos: i32,
    pub state: String,
}

#[derive(Serialize)]
pub struct Added {
    /// "added" or "already_on_list"
    pub result: &'static str,
    pub list: String,
    pub item: Entry,
    /// false when the item was not in the catalog and has just been created
    pub known: bool,
}

/// What the event log says about one item. Averages are in days and are
/// None until there is enough history to compute them.
#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ItemStats {
    pub id: Uuid,
    pub name: String,
    pub aisle: String,
    pub state: String,
    pub bought: i64,
    pub ran_out: i64,
    pub last_bought: Option<DateTime<Utc>>,
    pub last_out: Option<DateTime<Utc>>,
    /// Average gap between one purchase and the next.
    pub days_between_buys: Option<f64>,
    /// Average time from buying it to running out.
    pub days_it_lasts: Option<f64>,
    /// Average time from running out to buying it again.
    pub days_without: Option<f64>,
}

#[derive(Serialize, FromRow)]
pub struct Event {
    pub name: String,
    pub kind: String,
    pub source: String,
    pub list: Option<String>,
    pub at: DateTime<Utc>,
}

/// Who caused a change, for the event log.
#[derive(Clone, Copy)]
pub enum Source {
    Voice,
    App,
    Pantry,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Voice => "voice",
            Source::App => "app",
            Source::Pantry => "pantry",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stock {
    Stocked,
    Out,
}

impl Stock {
    fn as_str(self) -> &'static str {
        match self {
            Stock::Stocked => "STOCKED",
            Stock::Out => "OUT",
        }
    }
}

const ENTRY: &str = "SELECT e.id, e.item_id, i.name, e.quantity, e.checked, a.name AS aisle, a.position AS aisle_pos
     FROM list_entries e JOIN items i ON i.id = e.item_id JOIN aisles a ON a.id = i.aisle_id";

pub async fn lists(db: &PgPool) -> AppResult<Vec<ListSummary>> {
    Ok(sqlx::query_as("SELECT id, name FROM lists ORDER BY position, name").fetch_all(db).await?)
}

pub async fn list(db: &PgPool, list_id: Uuid) -> AppResult<ListDetail> {
    let head: ListSummary = sqlx::query_as("SELECT id, name FROM lists WHERE id = $1")
        .bind(list_id)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound("no such list"))?;
    let items = sqlx::query_as(&format!("{ENTRY} WHERE e.list_id = $1 ORDER BY e.added_at"))
        .bind(list_id)
        .fetch_all(db)
        .await?;
    Ok(ListDetail { id: head.id, name: head.name, items })
}

pub async fn list_by_name(db: &PgPool, name: &str) -> AppResult<ListSummary> {
    sqlx::query_as("SELECT id, name FROM lists WHERE lower(name) = lower($1)")
        .bind(name.trim())
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound("no such list"))
}

pub async fn item_names(db: &PgPool) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT name FROM items ORDER BY name").fetch_all(db).await?)
}

/// Set the coarse state. Returns true if it actually changed.
async fn set_state(tx: &mut PgConnection, item_id: Uuid, state: Stock) -> AppResult<bool> {
    let changed = sqlx::query(
        "UPDATE items SET stock_state = $2, state_changed_at = now()
         WHERE id = $1 AND stock_state <> $2",
    )
    .bind(item_id)
    .bind(state.as_str())
    .execute(tx)
    .await?
    .rows_affected();
    Ok(changed > 0)
}

async fn record(tx: &mut PgConnection, item_id: Uuid, kind: &str, source: Source, list_id: Option<Uuid>) -> AppResult<()> {
    sqlx::query("INSERT INTO item_events (item_id, kind, source, list_id) VALUES ($1, $2, $3, $4)")
        .bind(item_id)
        .bind(kind)
        .bind(source.as_str())
        .bind(list_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE items SET last_bought_at =
            (SELECT max(at) FROM item_events WHERE item_id = $1 AND kind = 'BOUGHT') WHERE id = $1",
    )
    .bind(item_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// Put an item on a list (un-checking it if it was in the cart) and mark it OUT.
async fn put_on_list(tx: &mut PgConnection, list_id: Uuid, item_id: Uuid, source: Source) -> AppResult<(&'static str, Uuid)> {
    let existing: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT id, checked FROM list_entries WHERE list_id = $1 AND item_id = $2")
            .bind(list_id)
            .bind(item_id)
            .fetch_optional(&mut *tx)
            .await?;
    let outcome = match existing {
        Some((id, false)) => ("already_on_list", id),
        Some((id, true)) => {
            sqlx::query("UPDATE list_entries SET checked = FALSE, checked_at = NULL, added_at = now() WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            ("added", id)
        }
        None => {
            let id: Uuid =
                sqlx::query_scalar("INSERT INTO list_entries (list_id, item_id) VALUES ($1, $2) RETURNING id")
                    .bind(list_id)
                    .bind(item_id)
                    .fetch_one(&mut *tx)
                    .await?;
            ("added", id)
        }
    };
    if set_state(tx, item_id, Stock::Out).await? {
        record(tx, item_id, "OUT", source, Some(list_id)).await?;
    }
    Ok(outcome)
}

/// "I'm out of X": find X in the catalog (or create it under Other) and list it.
pub async fn add(db: &PgPool, list: &ListSummary, raw: &str, source: Source) -> AppResult<Added> {
    let variants = names::variants(raw);
    let mut tx = db.begin().await?;
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM items WHERE name_key = ANY($1) ORDER BY array_position($1, name_key) LIMIT 1",
    )
    .bind(&variants)
    .fetch_optional(&mut *tx)
    .await?;
    let known = found.is_some();
    let item_id = match found {
        Some(id) => id,
        None => {
            sqlx::query_scalar(
                "INSERT INTO items (name, name_key, aisle_id)
                 VALUES ($1, $2, (SELECT id FROM aisles WHERE name = 'Other')) RETURNING id",
            )
            .bind(names::display(raw))
            .bind(&variants[0])
            .fetch_one(&mut *tx)
            .await?
        }
    };
    let (result, entry_id) = put_on_list(&mut tx, list.id, item_id, source).await?;
    let item: Entry = sqlx::query_as(&format!("{ENTRY} WHERE e.id = $1")).bind(entry_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Added { result, list: list.name.clone(), item, known })
}

/// In the cart means it is coming home; taking it back out means we still need it.
pub async fn set_checked(db: &PgPool, entry_id: Uuid, checked: bool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let changed: Option<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE list_entries SET checked = $2, checked_at = CASE WHEN $2 THEN now() END
         WHERE id = $1 AND checked <> $2 RETURNING item_id, list_id",
    )
    .bind(entry_id)
    .bind(checked)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((item_id, list_id)) = changed else {
        // Either already in that state (a repeated tap or a replayed change) or gone.
        let exists: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM list_entries WHERE id = $1").bind(entry_id).fetch_optional(&mut *tx).await?;
        return exists.map(|_| ()).ok_or(AppError::NotFound("no such entry"));
    };
    if checked {
        set_state(&mut tx, item_id, Stock::Stocked).await?;
        record(&mut tx, item_id, "BOUGHT", Source::App, Some(list_id)).await?;
    } else {
        // An un-check is an undo, not a new run-out: take the purchase back out of the log.
        sqlx::query(
            "DELETE FROM item_events WHERE kind = 'BOUGHT' AND id =
                (SELECT id FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1)",
        )
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE items SET stock_state = 'OUT', state_changed_at = now(), last_bought_at =
                (SELECT max(at) FROM item_events WHERE item_id = $1 AND kind = 'BOUGHT') WHERE id = $1",
        )
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Removing an entry that is already gone is fine (the other phone got there first).
pub async fn delete_entry(db: &PgPool, entry_id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM list_entries WHERE id = $1").bind(entry_id).execute(db).await?;
    Ok(())
}

pub async fn pantry(db: &PgPool) -> AppResult<Vec<Staple>> {
    Ok(sqlx::query_as(
        "SELECT i.id, i.name, a.name AS aisle, a.position AS aisle_pos, i.stock_state AS state
         FROM items i JOIN aisles a ON a.id = i.aisle_id
         WHERE i.is_staple ORDER BY a.position, i.name",
    )
    .fetch_all(db)
    .await?)
}

/// Pantry tap. OUT also puts it on `default_list`; STOCKED takes it off every list.
pub async fn set_stock(db: &PgPool, item_id: Uuid, state: Stock, default_list: &ListSummary) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM items WHERE id = $1").bind(item_id).fetch_optional(&mut *tx).await?;
    if exists.is_none() {
        return Err(AppError::NotFound("no such item"));
    }
    match state {
        Stock::Out => {
            put_on_list(&mut tx, default_list.id, item_id, Source::Pantry).await?;
        }
        Stock::Stocked => {
            sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked")
                .bind(item_id)
                .execute(&mut *tx)
                .await?;
            if set_state(&mut tx, item_id, Stock::Stocked).await? {
                record(&mut tx, item_id, "HAVE", Source::Pantry, None).await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Buying frequency and run-out numbers for every item that has any history.
pub async fn stats(db: &PgPool) -> AppResult<Vec<ItemStats>> {
    Ok(sqlx::query_as(
        "WITH ev AS (
            SELECT item_id, kind, at,
                   lead(kind) OVER w AS next_kind, lead(at) OVER w AS next_at
            FROM item_events WINDOW w AS (PARTITION BY item_id ORDER BY at, id)
         ), per_item AS (
            SELECT item_id,
                   count(*) FILTER (WHERE kind = 'BOUGHT') AS bought,
                   count(*) FILTER (WHERE kind = 'OUT') AS ran_out,
                   max(at) FILTER (WHERE kind = 'BOUGHT') AS last_bought,
                   max(at) FILTER (WHERE kind = 'OUT') AS last_out,
                   (EXTRACT(EPOCH FROM avg(next_at - at) FILTER (WHERE kind = 'BOUGHT' AND next_kind = 'OUT')) / 86400)::float8 AS days_it_lasts,
                   (EXTRACT(EPOCH FROM avg(next_at - at) FILTER (WHERE kind = 'OUT' AND next_kind = 'BOUGHT')) / 86400)::float8 AS days_without
            FROM ev GROUP BY item_id
         ), buys AS (
            SELECT item_id, at - lag(at) OVER (PARTITION BY item_id ORDER BY at, id) AS gap
            FROM item_events WHERE kind = 'BOUGHT'
         ), gaps AS (
            SELECT item_id, (EXTRACT(EPOCH FROM avg(gap)) / 86400)::float8 AS days_between_buys
            FROM buys WHERE gap IS NOT NULL GROUP BY item_id
         )
         SELECT i.id, i.name, a.name AS aisle, i.stock_state AS state,
                p.bought, p.ran_out, p.last_bought, p.last_out,
                g.days_between_buys, p.days_it_lasts, p.days_without
         FROM per_item p
         JOIN items i ON i.id = p.item_id
         JOIN aisles a ON a.id = i.aisle_id
         LEFT JOIN gaps g ON g.item_id = p.item_id
         ORDER BY p.bought DESC, p.ran_out DESC, i.name",
    )
    .fetch_all(db)
    .await?)
}

/// The raw log, newest first, for checking the numbers or exporting them.
pub async fn events(db: &PgPool, limit: i64) -> AppResult<Vec<Event>> {
    Ok(sqlx::query_as(
        "SELECT i.name, e.kind, e.source, l.name AS list, e.at
         FROM item_events e JOIN items i ON i.id = e.item_id LEFT JOIN lists l ON l.id = e.list_id
         ORDER BY e.at DESC, e.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?)
}
