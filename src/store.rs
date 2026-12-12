//! All database access. The rules of the inventory live here:
//!   * putting an item on a list means we are OUT of it
//!   * checking it off in the store means it is STOCKED
//!   * saying we have it takes it off the lists
//!   * LOW means some is left: it comes off the lists and shows as optional
//!   * taking something straight back off a list is an undo, not a purchase
//!   * listing something and buying it within minutes is a purchase, not a run-out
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
    pub note: String,
    pub checked: bool,
    pub aisle: String,
    pub aisle_pos: i32,
    /// Shown in the Pantry.
    pub staple: bool,
    /// The list this item normally goes on, if one was chosen.
    pub usual_list_id: Option<Uuid>,
}

#[derive(Serialize, FromRow)]
pub struct Aisle {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
}

/// Changes to an item itself (not to one line on a list). None = leave alone.
#[derive(Default)]
pub struct ItemPatch {
    pub name: Option<String>,
    pub aisle_id: Option<Uuid>,
    pub staple: Option<bool>,
    pub usual_list_id: Option<Option<Uuid>>,
}

/// How long after listing something a removal still counts as "oops".
const UNDO_WINDOW: &str = "10 minutes";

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
    pub usual_list_id: Option<Uuid>,
    /// Kept in the Pantry (a low item that is not a staple is listed too).
    pub staple: bool,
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
    /// Typical (median) time from one run-out to the next; needs three gaps.
    pub runs_out_every: Option<f64>,
    /// Typical (median) gap between the last few purchases; needs three purchases.
    pub usual_gap: Option<f64>,
    pub days_since_bought: Option<f64>,
    /// Not on a list, but going by its history it is about to run out.
    pub due: bool,
}

/// How the household shops, from the days anything was bought.
#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Rhythm {
    /// Days in the last four weeks with at least one purchase.
    pub trips_4w: i64,
    /// 0 = Sunday. None until a day stands out (at least three trips on it).
    pub usual_day: Option<i32>,
    pub last_trip: Option<DateTime<Utc>>,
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
    Low,
    Out,
}

impl Stock {
    fn as_str(self) -> &'static str {
        match self {
            Stock::Stocked => "STOCKED",
            Stock::Low => "LOW",
            Stock::Out => "OUT",
        }
    }
}

/// The newest event of the item bound as $1.
const LATEST: &str = "(SELECT id FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1)";

const ENTRY: &str = "SELECT e.id, e.item_id, i.name, e.quantity, e.note, e.checked, a.name AS aisle, a.position AS aisle_pos,
            i.is_staple AS staple, i.usual_list_id
     FROM list_entries e JOIN items i ON i.id = e.item_id JOIN aisles a ON a.id = i.aisle_id";

/// 404 unless the row exists.
async fn require(tx: &mut PgConnection, table: &str, id: Uuid, missing: &'static str) -> AppResult<()> {
    let found: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1)")).bind(id).fetch_one(tx).await?;
    if found { Ok(()) } else { Err(AppError::NotFound(missing)) }
}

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

pub async fn aisles(db: &PgPool) -> AppResult<Vec<Aisle>> {
    Ok(sqlx::query_as("SELECT id, name, position FROM aisles ORDER BY position").fetch_all(db).await?)
}

/// Catalog lookup by spoken or typed name: (id, name, usual list).
async fn find_item(tx: &mut PgConnection, raw: &str) -> AppResult<Option<(Uuid, String, Option<Uuid>)>> {
    Ok(sqlx::query_as(
        "SELECT id, name, usual_list_id FROM items WHERE name_key = ANY($1)
         ORDER BY array_position($1, name_key) LIMIT 1",
    )
    .bind(names::variants(raw))
    .fetch_optional(tx)
    .await?)
}

/// Make the coarse state agree with the newest event (or UNKNOWN if there is none).
async fn state_from_log(tx: &mut PgConnection, item_id: Uuid) -> AppResult<()> {
    sqlx::query(
        "UPDATE items SET state_changed_at = now(),
            stock_state = COALESCE((SELECT CASE kind WHEN 'OUT' THEN 'OUT' WHEN 'LOW' THEN 'LOW' ELSE 'STOCKED' END
                                    FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1), 'UNKNOWN'),
            last_bought_at = (SELECT max(at) FROM item_events WHERE item_id = $1 AND kind = 'BOUGHT')
         WHERE id = $1",
    )
    .bind(item_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// An item that was listed moments ago and is now on no list was a mistake:
/// forget that we "ran out" so it does not show up in the numbers.
async fn forget_if_mistake(tx: &mut PgConnection, item_id: Uuid) -> AppResult<()> {
    let still_listed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM list_entries WHERE item_id = $1 AND NOT checked)")
            .bind(item_id)
            .fetch_one(&mut *tx)
            .await?;
    if still_listed {
        return Ok(());
    }
    if forget_fresh_out(tx, item_id).await? {
        state_from_log(tx, item_id).await?;
    }
    Ok(())
}

/// Drop the item's newest event if it is an OUT from the last few minutes.
async fn forget_fresh_out(tx: &mut PgConnection, item_id: Uuid) -> AppResult<bool> {
    let forgotten = sqlx::query(&format!(
        "DELETE FROM item_events WHERE kind = 'OUT' AND at > now() - interval '{UNDO_WINDOW}' AND id = {LATEST}"
    ))
    .bind(item_id)
    .execute(tx)
    .await?
    .rows_affected();
    Ok(forgotten > 0)
}

async fn latest_kind(tx: &mut PgConnection, item_id: Uuid) -> AppResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT kind FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1")
        .bind(item_id)
        .fetch_optional(tx)
        .await?)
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
/// It goes on `named` if a list was named, else the item's usual list, else `fallback`.
pub async fn add(db: &PgPool, named: Option<&ListSummary>, fallback: &ListSummary, raw: &str, source: Source) -> AppResult<Added> {
    let variants = names::variants(raw);
    let mut tx = db.begin().await?;
    let found = find_item(&mut tx, raw).await?;
    let known = found.is_some();
    let usual: Option<ListSummary> = match (named, &found) {
        (None, Some((_, _, Some(usual_id)))) => {
            sqlx::query_as("SELECT id, name FROM lists WHERE id = $1").bind(usual_id).fetch_optional(&mut *tx).await?
        }
        _ => None,
    };
    let list = named.or(usual.as_ref()).unwrap_or(fallback);
    let item_id = match found {
        Some((id, _, _)) => id,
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
        return require(&mut tx, "list_entries", entry_id, "no such entry").await;
    };
    if checked {
        // Typed in at the store and put straight in the cart: we never ran out of it.
        forget_fresh_out(&mut tx, item_id).await?;
        set_state(&mut tx, item_id, Stock::Stocked).await?;
        record(&mut tx, item_id, "BOUGHT", Source::App, Some(list_id)).await?;
    } else {
        // An un-check is an undo, not a new run-out: take the purchase back out of the log.
        sqlx::query(&format!("DELETE FROM item_events WHERE kind = 'BOUGHT' AND id = {LATEST}"))
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        // Back on the list with no run-out on record (it was bought on the spot): it is one now.
        if latest_kind(&mut tx, item_id).await?.as_deref() != Some("OUT") {
            record(&mut tx, item_id, "OUT", Source::App, Some(list_id)).await?;
        }
        state_from_log(&mut tx, item_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Removing an entry that is already gone is fine (the other phone got there first).
/// Clearing a bought item just tidies the list; removing an unbought one may be an undo.
pub async fn delete_entry(db: &PgPool, entry_id: Uuid) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let gone: Option<(Uuid, bool)> =
        sqlx::query_as("DELETE FROM list_entries WHERE id = $1 RETURNING item_id, checked")
            .bind(entry_id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some((item_id, false)) = gone {
        forget_if_mistake(&mut tx, item_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Quantity, note, or which list a line is on. Moving onto a list that already
/// has the item just drops this line.
pub async fn update_entry(db: &PgPool, entry_id: Uuid, quantity: Option<i32>, note: Option<&str>, list_id: Option<Uuid>) -> AppResult<()> {
    if quantity.is_some_and(|q| !(1..=99).contains(&q)) {
        return Err(AppError::Invalid("quantity must be 1-99"));
    }
    if note.is_some_and(|n| n.chars().count() > 80) {
        return Err(AppError::Invalid("note must be 80 characters or fewer"));
    }
    let mut tx = db.begin().await?;
    let found = sqlx::query(
        "UPDATE list_entries SET quantity = COALESCE($2, quantity), note = COALESCE($3, note) WHERE id = $1",
    )
    .bind(entry_id)
    .bind(quantity)
    .bind(note.map(str::trim))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if found == 0 {
        return Err(AppError::NotFound("no such entry"));
    }
    if let Some(list_id) = list_id {
        require(&mut tx, "lists", list_id, "no such list").await?;
        let moved = sqlx::query(
            "UPDATE list_entries e SET list_id = $2 WHERE e.id = $1 AND NOT EXISTS
                (SELECT 1 FROM list_entries o WHERE o.list_id = $2 AND o.item_id = e.item_id)",
        )
        .bind(entry_id)
        .bind(list_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if moved == 0 {
            sqlx::query("DELETE FROM list_entries WHERE id = $1 AND list_id <> $2")
                .bind(entry_id)
                .bind(list_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Rename, re-aisle, add to or drop from the Pantry, set the usual store.
pub async fn update_item(db: &PgPool, item_id: Uuid, patch: ItemPatch) -> AppResult<()> {
    let mut tx = db.begin().await?;
    require(&mut tx, "items", item_id, "no such item").await?;
    if let Some(name) = patch.name.as_deref().map(str::trim) {
        if name.is_empty() || name.chars().count() > 120 {
            return Err(AppError::Invalid("item must be 1-120 characters"));
        }
        let key = names::key(name);
        let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE name_key = $1 AND id <> $2)")
            .bind(&key)
            .bind(item_id)
            .fetch_one(&mut *tx)
            .await?;
        if taken {
            return Err(AppError::Invalid("there is already an item with that name"));
        }
        sqlx::query("UPDATE items SET name = $2, name_key = $3 WHERE id = $1")
            .bind(item_id)
            .bind(name)
            .bind(&key)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(aisle_id) = patch.aisle_id {
        let moved = sqlx::query("UPDATE items SET aisle_id = $2 WHERE id = $1 AND EXISTS (SELECT 1 FROM aisles WHERE id = $2)")
            .bind(item_id)
            .bind(aisle_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if moved == 0 {
            return Err(AppError::NotFound("no such aisle"));
        }
    }
    if let Some(staple) = patch.staple {
        sqlx::query("UPDATE items SET is_staple = $2 WHERE id = $1").bind(item_id).bind(staple).execute(&mut *tx).await?;
    }
    if let Some(usual) = patch.usual_list_id {
        let set = sqlx::query(
            "UPDATE items SET usual_list_id = $2 WHERE id = $1 AND ($2 IS NULL OR EXISTS (SELECT 1 FROM lists WHERE id = $2))",
        )
        .bind(item_id)
        .bind(usual)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if set == 0 {
            return Err(AppError::NotFound("no such list"));
        }
    }
    tx.commit().await?;
    Ok(())
}

pub async fn pantry(db: &PgPool) -> AppResult<Vec<Staple>> {
    Ok(sqlx::query_as(
        "SELECT i.id, i.name, a.name AS aisle, a.position AS aisle_pos, i.stock_state AS state, i.usual_list_id,
                i.is_staple AS staple
         FROM items i JOIN aisles a ON a.id = i.aisle_id
         WHERE i.is_staple OR i.stock_state = 'LOW' ORDER BY a.position, i.name",
    )
    .fetch_all(db)
    .await?)
}

/// Pantry tap. OUT also puts it on its usual list (else `default_list`); STOCKED and LOW take it
/// off every list. Going back from OUT within minutes is a correction, not a run-out.
pub async fn set_stock(db: &PgPool, item_id: Uuid, state: Stock, default_list: &ListSummary) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let found: Option<(Option<Uuid>,)> =
        sqlx::query_as("SELECT usual_list_id FROM items WHERE id = $1").bind(item_id).fetch_optional(&mut *tx).await?;
    let Some((usual,)) = found else {
        return Err(AppError::NotFound("no such item"));
    };
    match state {
        Stock::Out => {
            put_on_list(&mut tx, usual.unwrap_or(default_list.id), item_id, Source::Pantry).await?;
        }
        Stock::Stocked | Stock::Low => {
            sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked")
                .bind(item_id)
                .execute(&mut *tx)
                .await?;
            if forget_fresh_out(&mut tx, item_id).await? {
                state_from_log(&mut tx, item_id).await?;
            }
            if set_state(&mut tx, item_id, state).await? {
                let kind = if state == Stock::Low { "LOW" } else { "HAVE" };
                record(&mut tx, item_id, kind, Source::Pantry, None).await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

/// "Bought it" for something that was not on a list (or was, and nobody checked it off).
/// Counts as a purchase even when it was already in the house.
pub async fn bought(db: &PgPool, item_id: Uuid, source: Source) -> AppResult<()> {
    let mut tx = db.begin().await?;
    require(&mut tx, "items", item_id, "no such item").await?;
    sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked").bind(item_id).execute(&mut *tx).await?;
    // A second tap or a replayed change is the same purchase.
    let just_bought: bool = sqlx::query_scalar(&format!(
        "SELECT COALESCE((SELECT kind = 'BOUGHT' AND at > now() - interval '{UNDO_WINDOW}'
                          FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1), FALSE)"
    ))
    .bind(item_id)
    .fetch_one(&mut *tx)
    .await?;
    if !just_bought {
        forget_fresh_out(&mut tx, item_id).await?;
        set_state(&mut tx, item_id, Stock::Stocked).await?;
        record(&mut tx, item_id, "BOUGHT", source, None).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// First-time setup: every staple nobody has marked yet is assumed to be in the house.
pub async fn baseline(db: &PgPool) -> AppResult<u64> {
    Ok(sqlx::query(
        "WITH changed AS (
            UPDATE items SET stock_state = 'STOCKED', state_changed_at = now()
            WHERE is_staple AND stock_state = 'UNKNOWN' RETURNING id
         )
         INSERT INTO item_events (item_id, kind, source) SELECT id, 'HAVE', 'pantry' FROM changed",
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Voice "we have X" or "we're low on X". Returns the item's name, or None if it is not in the catalog.
pub async fn stock_by_name(db: &PgPool, raw: &str, state: Stock, default_list: &ListSummary) -> AppResult<Option<String>> {
    let mut conn = db.acquire().await?;
    let Some((id, name, _)) = find_item(&mut conn, raw).await? else {
        return Ok(None);
    };
    drop(conn);
    set_stock(db, id, state, default_list).await?;
    Ok(Some(name))
}

/// Voice "take X off the list". Returns (name, whether anything was removed).
pub async fn remove_by_name(db: &PgPool, raw: &str) -> AppResult<Option<(String, bool)>> {
    let mut tx = db.begin().await?;
    let Some((id, name, _)) = find_item(&mut tx, raw).await? else {
        return Ok(None);
    };
    let removed = sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if removed > 0 {
        forget_if_mistake(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(Some((name, removed > 0)))
}

/// Buying frequency and run-out numbers for every item that has any history.
pub async fn stats(db: &PgPool) -> AppResult<Vec<ItemStats>> {
    Ok(sqlx::query_as(
        "WITH ev AS (
            SELECT item_id, kind, at,
                   lead(kind) OVER w AS next_kind, lead(at) OVER w AS next_at
            FROM item_events WHERE kind IN ('OUT', 'BOUGHT') WINDOW w AS (PARTITION BY item_id ORDER BY at, id)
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
            SELECT item_id, at, at - lag(at) OVER (PARTITION BY item_id ORDER BY at, id) AS gap
            FROM item_events WHERE kind = 'BOUGHT'
         ), gaps AS (
            SELECT item_id, (EXTRACT(EPOCH FROM avg(gap)) / 86400)::float8 AS days_between_buys
            FROM buys WHERE gap IS NOT NULL GROUP BY item_id
         ), recent AS (
            SELECT item_id, gap, row_number() OVER (PARTITION BY item_id ORDER BY at DESC) AS n
            FROM buys WHERE gap IS NOT NULL
         ), usual AS (
            SELECT item_id, (EXTRACT(EPOCH FROM percentile_cont(0.5) WITHIN GROUP (ORDER BY gap)) / 86400)::float8 AS usual_gap
            FROM recent WHERE n <= 5 GROUP BY item_id HAVING count(*) >= 2
         ), outs AS (
            SELECT item_id, at - lag(at) OVER (PARTITION BY item_id ORDER BY at, id) AS gap
            FROM item_events WHERE kind = 'OUT'
         ), cycle AS (
            SELECT item_id, (EXTRACT(EPOCH FROM percentile_cont(0.5) WITHIN GROUP (ORDER BY gap)) / 86400)::float8 AS runs_out_every
            FROM outs WHERE gap IS NOT NULL GROUP BY item_id HAVING count(*) >= 3
         )
         SELECT i.id, i.name, a.name AS aisle, i.stock_state AS state,
                p.bought, p.ran_out, p.last_bought, p.last_out,
                g.days_between_buys, p.days_it_lasts, p.days_without, c.runs_out_every, u.usual_gap,
                (EXTRACT(EPOCH FROM now() - p.last_bought) / 86400)::float8 AS days_since_bought,
                i.stock_state <> 'OUT' AND COALESCE(
                    -- Bought on a rhythm and it's about time (but not something we stopped buying).
                    EXTRACT(EPOCH FROM now() - p.last_bought) / 86400 BETWEEN 0.9 * u.usual_gap AND 3 * u.usual_gap
                    OR EXTRACT(EPOCH FROM now() - p.last_out) / 86400 >= 0.8 * c.runs_out_every, FALSE) AS due
         FROM per_item p
         JOIN items i ON i.id = p.item_id
         JOIN aisles a ON a.id = i.aisle_id
         LEFT JOIN gaps g ON g.item_id = p.item_id
         LEFT JOIN cycle c ON c.item_id = p.item_id
         LEFT JOIN usual u ON u.item_id = p.item_id
         ORDER BY p.bought DESC, p.ran_out DESC, i.name",
    )
    .fetch_all(db)
    .await?)
}

pub async fn rhythm(db: &PgPool) -> AppResult<Rhythm> {
    Ok(sqlx::query_as(
        "WITH trips AS (SELECT DISTINCT (at AT TIME ZONE 'America/Los_Angeles')::date AS day FROM item_events WHERE kind = 'BOUGHT')
         SELECT (SELECT count(*) FROM trips WHERE day > (now() AT TIME ZONE 'America/Los_Angeles')::date - 28) AS trips_4w,
                (SELECT EXTRACT(DOW FROM day)::int FROM trips GROUP BY 1 HAVING count(*) >= 3
                 ORDER BY count(*) DESC, 1 LIMIT 1) AS usual_day,
                (SELECT max(at) FROM item_events WHERE kind = 'BOUGHT') AS last_trip",
    )
    .fetch_one(db)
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
