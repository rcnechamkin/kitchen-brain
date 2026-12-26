//! All database access. The rules of the inventory live here:
//!   * putting an item on a list means we are OUT of it
//!   * checking it off in the store means it is STOCKED
//!   * saying we have it takes it off the lists
//!   * LOW means some is left: it comes off the lists and shows as optional
//!   * taking something straight back off a list is an undo, not a purchase
//!   * listing something and buying it within minutes is a purchase, not a run-out
//!   * taking something off a list long after listing it means we don't need it after all
//!   * ticking an item off takes it off the other store's list too
//!
//! Every real change of state is also written to `item_events`, which is
//! what the buying-frequency and run-out numbers are computed from.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::names;

#[derive(Serialize, FromRow)]
pub struct ListSummary {
    pub id: Uuid,
    pub name: String,
    /// The main store: where voice adds and Pantry "out" taps go when no store is named.
    #[sqlx(default)]
    pub main: bool,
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
    /// The list this item normally goes on, if one was chosen (the first of `usual_list_ids`).
    pub usual_list_id: Option<Uuid>,
    /// The stores it can be bought at; empty = any store.
    pub usual_list_ids: Vec<Uuid>,
    /// The list this line is on, and its store's name.
    pub list_id: Uuid,
    pub list: String,
    /// The name the adding phone gave itself; empty for voice.
    pub added_by: String,
    pub checked_by: String,
    pub added_at: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Aisle {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
    /// The category its things are in unless they pick their own; None = Other.
    #[sqlx(default)]
    pub category_id: Option<Uuid>,
}

/// What kind of thing ("Cleaning & laundry"), whatever store it comes from.
#[derive(Serialize, FromRow)]
pub struct Category {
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
    /// Older clients: one store (Some(None) = any store). Sets the whole set to just it.
    pub usual_list_id: Option<Option<Uuid>>,
    /// The stores it can be bought at, first = where "out" files it; empty = any store.
    /// Wins over `usual_list_id` when both are sent.
    pub usual_list_ids: Option<Vec<Uuid>>,
    pub usual_quantity: Option<i32>,
    /// Some(None) = follow its aisle's category again.
    pub category_id: Option<Option<Uuid>>,
}

/// How long after listing something a removal still counts as "oops".
const UNDO_WINDOW: &str = "10 minutes";

#[derive(Serialize)]
pub struct ListDetail {
    pub id: Uuid,
    pub name: String,
    pub items: Vec<Entry>,
    /// Unbought lines on other stores' lists that can be bought here too (the item's
    /// stores are any store, or include this one). Each is the real line on its own list.
    #[serde(rename = "alsoHere")]
    pub also_here: Vec<Entry>,
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Staple {
    pub id: Uuid,
    pub name: String,
    pub aisle: String,
    pub aisle_pos: i32,
    pub category: String,
    pub category_pos: i32,
    /// Set when the item picked its own category rather than following its aisle.
    pub category_id: Option<Uuid>,
    pub state: String,
    pub usual_list_id: Option<Uuid>,
    pub usual_list_ids: Vec<Uuid>,
    /// Kept in the Pantry (a low item that is not a staple is listed too).
    pub staple: bool,
    pub usual_quantity: i32,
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
    /// Days since it was last bought or someone said we have it.
    pub days_since_bought: Option<f64>,
    /// How much the recent gaps differ, as a share of the usual one (0 = like clockwork).
    pub gap_spread: Option<f64>,
    /// The last few purchases, oldest first.
    pub recent: Vec<DateTime<Utc>>,
    pub usual_quantity: i32,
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
    pub who: String,
    pub list: Option<String>,
    pub at: DateTime<Utc>,
}

/// Saved items that go on a list together.
#[derive(Serialize, FromRow)]
pub struct Set {
    pub id: Uuid,
    pub name: String,
    pub items: Vec<String>,
}

/// Someone ticking things off in a store right now.
#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Shopper {
    pub who: String,
    pub list_id: Uuid,
    pub list: String,
    pub since: DateTime<Utc>,
}

/// Who caused a change, for the event log.
#[derive(Clone, Copy)]
pub enum Source {
    Voice,
    App,
    Pantry,
    /// Another program on the household's behalf (Kern's assistant), through `apply_change`.
    Assistant,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Voice => "voice",
            Source::App => "app",
            Source::Pantry => "pantry",
            Source::Assistant => "assistant",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stock {
    /// Only as an undo: back to not marked.
    Unknown,
    Stocked,
    Low,
    Out,
}

impl Stock {
    fn as_str(self) -> &'static str {
        match self {
            Stock::Unknown => "UNKNOWN",
            Stock::Stocked => "STOCKED",
            Stock::Low => "LOW",
            Stock::Out => "OUT",
        }
    }
}

/// A purchase, or someone looking in the cupboard and saying we have it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Restock {
    Bought,
    Have,
}

/// The newest event of the item bound as $1.
const LATEST: &str = "(SELECT id FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1)";

/// Lines are ordered by the learned walk round a store (`aisle_walk`): `walk` is the
/// store whose walk to use (`e.list_id` for a line's own store).
fn entry_sql(walk: &str) -> String {
    format!(
        "SELECT e.id, e.item_id, i.name, e.quantity, e.note, e.checked, a.name AS aisle, w.pos AS aisle_pos,
            i.is_staple AS staple, i.usual_list_id, i.usual_list_ids, e.list_id, l.name AS list,
            e.added_by, e.checked_by, e.added_at, e.checked_at
     FROM list_entries e JOIN items i ON i.id = e.item_id JOIN aisles a ON a.id = i.aisle_id
     JOIN lists l ON l.id = e.list_id
     JOIN aisle_walk w ON w.list_id = {walk} AND w.aisle_id = i.aisle_id"
    )
}

/// The item `i` can be bought at the store bound as `$n`: any store, or one of its stores.
fn sold_at(n: u8) -> String {
    format!("(cardinality(i.usual_list_ids) = 0 OR ${n} = ANY(i.usual_list_ids))")
}

/// How long ticking something keeps you down as "in the store".
const SHOPPING_FOR: &str = "1 hour";

/// 404 unless the row exists.
async fn require(tx: &mut PgConnection, table: &str, id: Uuid, missing: &'static str) -> AppResult<()> {
    let found: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1)")).bind(id).fetch_one(tx).await?;
    if found {
        Ok(())
    } else {
        Err(AppError::NotFound(missing))
    }
}

pub async fn lists(db: &PgPool) -> AppResult<Vec<ListSummary>> {
    Ok(sqlx::query_as("SELECT id, name, is_default AS main FROM lists ORDER BY position, name").fetch_all(db).await?)
}

/// The main store; before one is marked, the one named in the config, else the first.
pub async fn main_list(db: &PgPool, configured: &str) -> AppResult<ListSummary> {
    sqlx::query_as(
        "SELECT id, name, is_default AS main FROM lists
         ORDER BY is_default DESC, lower(name) = lower($1) DESC, position LIMIT 1",
    )
    .bind(configured.trim())
    .fetch_optional(db)
    .await?
    .ok_or(AppError::NotFound("no such list"))
}

fn store_name(raw: &str) -> AppResult<&str> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(AppError::Invalid("store name must be 1-40 characters"));
    }
    Ok(name)
}

async fn name_free(tx: &mut PgConnection, table: &str, name: &str, except: Option<Uuid>, taken: &'static str) -> AppResult<()> {
    let found: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)"))
        .bind(name)
        .bind(except)
        .fetch_one(&mut *tx)
        .await?;
    if found {
        Err(AppError::Invalid(taken))
    } else {
        Ok(())
    }
}

/// Swap a row with the one before (-1) or after (+1) it in `position` order.
async fn shift_row(tx: &mut PgConnection, table: &str, id: Uuid, step: i32) -> AppResult<()> {
    if step == 0 {
        return Ok(());
    }
    let at: i32 = sqlx::query_scalar(&format!("SELECT position FROM {table} WHERE id = $1")).bind(id).fetch_one(&mut *tx).await?;
    let (cmp, order) = if step < 0 { ("<", "DESC") } else { (">", "ASC") };
    let neighbour: Option<(Uuid, i32)> = sqlx::query_as(&format!(
        "SELECT id, position FROM {table} WHERE position {cmp} $1 OR (position = $1 AND id {cmp} $2)
         ORDER BY position {order}, id {order} LIMIT 1"
    ))
    .bind(at)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((other, theirs)) = neighbour {
        let mine = if theirs == at { at + step.signum() } else { theirs };
        sqlx::query(&format!("UPDATE {table} SET position = $2 WHERE id = $1")).bind(other).bind(at).execute(&mut *tx).await?;
        sqlx::query(&format!("UPDATE {table} SET position = $2 WHERE id = $1")).bind(id).bind(mine).execute(&mut *tx).await?;
    }
    Ok(())
}

/// A new store, at the end (or at `position`, to put a deleted one back).
pub async fn create_list(db: &PgPool, raw: &str, position: Option<i32>) -> AppResult<ListSummary> {
    let name = store_name(raw)?;
    let mut tx = db.begin().await?;
    name_free(&mut tx, "lists", name, None, "there is already a store with that name").await?;
    let at: i32 = match position {
        Some(p) => {
            sqlx::query("UPDATE lists SET position = position + 1 WHERE position >= $1").bind(p).execute(&mut *tx).await?;
            p
        }
        None => sqlx::query_scalar("SELECT COALESCE(max(position), -1) + 1 FROM lists").fetch_one(&mut *tx).await?,
    };
    let list = sqlx::query_as("INSERT INTO lists (name, position) VALUES ($1, $2) RETURNING id, name, is_default AS main")
        .bind(name)
        .bind(at)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(list)
}

/// Rename a store, move it one tab earlier (-1) or later (+1), or make it the main one.
pub async fn update_list(db: &PgPool, id: Uuid, name: Option<&str>, shift: Option<i32>, main: Option<bool>) -> AppResult<ListSummary> {
    let mut tx = db.begin().await?;
    require(&mut tx, "lists", id, "no such list").await?;
    if let Some(raw) = name {
        let name = store_name(raw)?;
        name_free(&mut tx, "lists", name, Some(id), "there is already a store with that name").await?;
        sqlx::query("UPDATE lists SET name = $2 WHERE id = $1").bind(id).bind(name).execute(&mut *tx).await?;
    }
    if let Some(step) = shift {
        shift_row(&mut tx, "lists", id, step.signum()).await?;
    }
    if main == Some(true) {
        sqlx::query("UPDATE lists SET is_default = false WHERE is_default AND id <> $1").bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE lists SET is_default = true WHERE id = $1").bind(id).execute(&mut *tx).await?;
    }
    let list = sqlx::query_as("SELECT id, name, is_default AS main FROM lists WHERE id = $1").bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(list)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedList {
    pub name: String,
    pub position: i32,
    /// Where its unbought lines went.
    pub moved_to: String,
    pub moved: i64,
}

/// Delete a store. Its unbought lines go to the main store; the main store can't go.
pub async fn delete_list(db: &PgPool, id: Uuid, configured: &str) -> AppResult<DeletedList> {
    let main = main_list(db, configured).await?;
    let mut tx = db.begin().await?;
    let (name, position): (String, i32) =
        sqlx::query_as("SELECT name, position FROM lists WHERE id = $1").bind(id).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound("no such list"))?;
    if main.id == id {
        return Err(AppError::Invalid("the main store can't be deleted; make another store the main one first"));
    }
    let moved = sqlx::query(
        "UPDATE list_entries e SET list_id = $2 WHERE e.list_id = $1 AND NOT e.checked
           AND NOT EXISTS (SELECT 1 FROM list_entries x WHERE x.list_id = $2 AND x.item_id = e.item_id)",
    )
    .bind(id)
    .bind(main.id)
    .execute(&mut *tx)
    .await?
    .rows_affected() as i64;
    // Out of every item's set of stores; the next one becomes the usual (none left = any store).
    sqlx::query(
        "UPDATE items SET usual_list_ids = array_remove(usual_list_ids, $1), usual_list_id = (array_remove(usual_list_ids, $1))[1]
         WHERE $1 = ANY(usual_list_ids)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM lists WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(DeletedList { name, position, moved_to: main.name, moved })
}

pub async fn categories(db: &PgPool) -> AppResult<Vec<Category>> {
    Ok(sqlx::query_as("SELECT id, name, position FROM categories ORDER BY position, name").fetch_all(db).await?)
}

fn category_name(raw: &str) -> AppResult<&str> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(AppError::Invalid("category name must be 1-40 characters"));
    }
    Ok(name)
}

/// The category everything falls back to: what `OTHER` is for aisles.
const EFFECTIVE_CATEGORY: &str = "COALESCE(i.category_id, a.category_id, (SELECT id FROM categories WHERE name = 'Other'))";

/// A new category, just before Other (or at `position`, with `items` in it, to undo a delete).
pub async fn create_category(db: &PgPool, raw: &str, position: Option<i32>, items: &[Uuid]) -> AppResult<Category> {
    let name = category_name(raw)?;
    let mut tx = db.begin().await?;
    name_free(&mut tx, "categories", name, None, "there is already a category with that name").await?;
    let at: i32 = match position {
        Some(p) => p,
        None => {
            sqlx::query_scalar("SELECT COALESCE((SELECT position FROM categories WHERE name = $1), (SELECT COALESCE(max(position), -1) + 1 FROM categories))")
                .bind(OTHER)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    sqlx::query("UPDATE categories SET position = position + 1 WHERE position >= $1").bind(at).execute(&mut *tx).await?;
    let category: Category =
        sqlx::query_as("INSERT INTO categories (name, position) VALUES ($1, $2) RETURNING id, name, position").bind(name).bind(at).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE items SET category_id = $1 WHERE id = ANY($2)").bind(category.id).bind(items).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(category)
}

pub async fn update_category(db: &PgPool, id: Uuid, name: Option<&str>, shift: Option<i32>) -> AppResult<Category> {
    let mut tx = db.begin().await?;
    let current: Category = sqlx::query_as("SELECT id, name, position FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("no such category"))?;
    if let Some(raw) = name {
        let name = category_name(raw)?;
        if current.name == OTHER && name != OTHER {
            return Err(AppError::Invalid("Other can't be renamed"));
        }
        name_free(&mut tx, "categories", name, Some(id), "there is already a category with that name").await?;
        sqlx::query("UPDATE categories SET name = $2 WHERE id = $1").bind(id).bind(name).execute(&mut *tx).await?;
    }
    if let Some(step) = shift {
        shift_row(&mut tx, "categories", id, step.signum()).await?;
    }
    let category = sqlx::query_as("SELECT id, name, position FROM categories WHERE id = $1").bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(category)
}

/// Delete a category: its things fall back to Other. `moved` is everything that was in it,
/// so the delete can be undone.
pub async fn delete_category(db: &PgPool, id: Uuid) -> AppResult<Deleted> {
    let mut tx = db.begin().await?;
    let gone: Category = sqlx::query_as("SELECT id, name, position FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("no such category"))?;
    if gone.name == OTHER {
        return Err(AppError::Invalid("Other can't be deleted"));
    }
    let moved: Vec<Uuid> = sqlx::query_scalar(&format!("SELECT i.id FROM items i JOIN aisles a ON a.id = i.aisle_id WHERE {EFFECTIVE_CATEGORY} = $1"))
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM categories WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Deleted { name: gone.name, position: gone.position, moved })
}

/// Which category an aisle's things are in (None = Other).
pub async fn set_aisle_category(db: &PgPool, aisle_id: Uuid, category_id: Option<Uuid>) -> AppResult<()> {
    let set = sqlx::query("UPDATE aisles SET category_id = $2 WHERE id = $1 AND ($2 IS NULL OR EXISTS (SELECT 1 FROM categories WHERE id = $2))")
        .bind(aisle_id)
        .bind(category_id)
        .execute(db)
        .await?
        .rows_affected();
    if set == 0 {
        Err(AppError::NotFound("no such aisle or category"))
    } else {
        Ok(())
    }
}

pub async fn list(db: &PgPool, list_id: Uuid) -> AppResult<ListDetail> {
    let head: ListSummary =
        sqlx::query_as("SELECT id, name FROM lists WHERE id = $1").bind(list_id).fetch_optional(db).await?.ok_or(AppError::NotFound("no such list"))?;
    let items = sqlx::query_as(&format!("{} WHERE e.list_id = $1 ORDER BY e.added_at", entry_sql("e.list_id"))).bind(list_id).fetch_all(db).await?;
    // Waiting on another store's list, buyable here, and not on this list already.
    // One line per item (the first store in tab order), in this store's walk.
    let others: Vec<Entry> = sqlx::query_as(&format!(
        "{} WHERE e.list_id <> $1 AND NOT e.checked AND {}
           AND NOT EXISTS (SELECT 1 FROM list_entries x WHERE x.list_id = $1 AND x.item_id = e.item_id)
         ORDER BY l.position, l.name, e.added_at",
        entry_sql("$1"),
        sold_at(1),
    ))
    .bind(list_id)
    .fetch_all(db)
    .await?;
    let mut seen = std::collections::HashSet::new();
    let mut also_here: Vec<Entry> = others.into_iter().filter(|e| seen.insert(e.item_id)).collect();
    also_here.sort_by_key(|e| e.added_at);
    Ok(ListDetail { id: head.id, name: head.name, items, also_here })
}

pub async fn list_by_name(db: &PgPool, name: &str) -> AppResult<ListSummary> {
    sqlx::query_as("SELECT id, name FROM lists WHERE lower(name) = lower($1)")
        .bind(name.trim())
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound("no such list"))
}

pub async fn aisles(db: &PgPool) -> AppResult<Vec<Aisle>> {
    Ok(sqlx::query_as("SELECT id, name, position, category_id FROM aisles ORDER BY position").fetch_all(db).await?)
}

/// The aisle everything falls back to. It can't be renamed or deleted.
const OTHER: &str = "Other";

fn aisle_name(raw: &str) -> AppResult<&str> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(AppError::Invalid("aisle name must be 1-40 characters"));
    }
    Ok(name)
}

async fn aisle_name_free(tx: &mut PgConnection, name: &str, except: Option<Uuid>) -> AppResult<()> {
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM aisles WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)")
        .bind(name)
        .bind(except)
        .fetch_one(&mut *tx)
        .await?;
    if taken {
        Err(AppError::Invalid("there is already an aisle with that name"))
    } else {
        Ok(())
    }
}

/// A new aisle, just before Other (or at `position`, to put a deleted one back), with
/// `items` moved into it.
pub async fn create_aisle(db: &PgPool, raw: &str, position: Option<i32>, items: &[Uuid]) -> AppResult<Aisle> {
    let name = aisle_name(raw)?;
    let mut tx = db.begin().await?;
    aisle_name_free(&mut tx, name, None).await?;
    let at: i32 = match position {
        Some(p) => p,
        None => {
            sqlx::query_scalar("SELECT COALESCE((SELECT position FROM aisles WHERE name = $1), (SELECT COALESCE(max(position), -1) + 1 FROM aisles))")
                .bind(OTHER)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    sqlx::query("UPDATE aisles SET position = position + 1 WHERE position >= $1").bind(at).execute(&mut *tx).await?;
    let aisle: Aisle =
        sqlx::query_as("INSERT INTO aisles (name, position) VALUES ($1, $2) RETURNING id, name, position").bind(name).bind(at).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE items SET aisle_id = $1 WHERE id = ANY($2)").bind(aisle.id).bind(items).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(aisle)
}

/// Rename an aisle, or move it one step earlier (-1) or later (+1) in the store walk.
pub async fn update_aisle(db: &PgPool, id: Uuid, name: Option<&str>, shift: Option<i32>) -> AppResult<Aisle> {
    let mut tx = db.begin().await?;
    let current: Aisle = sqlx::query_as("SELECT id, name, position FROM aisles WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("no such aisle"))?;
    if let Some(raw) = name {
        let name = aisle_name(raw)?;
        if current.name == OTHER && name != OTHER {
            return Err(AppError::Invalid("Other can't be renamed"));
        }
        aisle_name_free(&mut tx, name, Some(id)).await?;
        sqlx::query("UPDATE aisles SET name = $2 WHERE id = $1").bind(id).bind(name).execute(&mut *tx).await?;
    }
    if let Some(step) = shift.filter(|s| *s != 0) {
        let order = if step < 0 { "DESC" } else { "ASC" };
        let cmp = if step < 0 { "<" } else { ">" };
        let neighbour: Option<Aisle> =
            sqlx::query_as(&format!("SELECT id, name, position FROM aisles WHERE position {cmp} $1 ORDER BY position {order} LIMIT 1"))
                .bind(current.position)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(n) = neighbour {
            sqlx::query("UPDATE aisles SET position = $2 WHERE id = $1").bind(n.id).bind(current.position).execute(&mut *tx).await?;
            sqlx::query("UPDATE aisles SET position = $2 WHERE id = $1").bind(id).bind(n.position).execute(&mut *tx).await?;
        }
    }
    let aisle = sqlx::query_as("SELECT id, name, position FROM aisles WHERE id = $1").bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(aisle)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    pub name: String,
    pub position: i32,
    /// The items that went to Other, so the delete can be undone.
    pub moved: Vec<Uuid>,
}

/// Delete an aisle; its items go to Other.
pub async fn delete_aisle(db: &PgPool, id: Uuid) -> AppResult<Deleted> {
    let mut tx = db.begin().await?;
    let gone: Aisle = sqlx::query_as("SELECT id, name, position FROM aisles WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("no such aisle"))?;
    if gone.name == OTHER {
        return Err(AppError::Invalid("Other can't be deleted"));
    }
    let moved: Vec<Uuid> = sqlx::query_scalar("UPDATE items SET aisle_id = (SELECT id FROM aisles WHERE name = $2) WHERE aisle_id = $1 RETURNING id")
        .bind(id)
        .bind(OTHER)
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM aisles WHERE id = $1").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Deleted { name: gone.name, position: gone.position, moved })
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

/// Like `find_item`, but for speech: if nothing is named exactly that, the one
/// catalog item that sounds nearly like it ("Zatter" -> Za'atar).
async fn find_heard(tx: &mut PgConnection, raw: &str) -> AppResult<Option<(Uuid, String, Option<Uuid>)>> {
    if let Some(found) = find_item(&mut *tx, raw).await? {
        return Ok(Some(found));
    }
    let all: Vec<(Uuid, String, Option<Uuid>)> = sqlx::query_as("SELECT id, name, usual_list_id FROM items").fetch_all(&mut *tx).await?;
    let names: Vec<String> = all.iter().map(|(_, name, _)| name.clone()).collect();
    Ok(names::closest(raw, &names).map(|at| all[at].clone()))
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

/// An unbought line was taken off and the item is on no other list. Moments after
/// listing it, that was a mistake: forget the run-out. Later, it means we don't
/// need it after all: it goes back to what it was before (low, or have).
async fn after_unlisted(tx: &mut PgConnection, item_id: Uuid, who: &str) -> AppResult<()> {
    let still_listed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM list_entries WHERE item_id = $1 AND NOT checked)").bind(item_id).fetch_one(&mut *tx).await?;
    if still_listed {
        return Ok(());
    }
    if forget_fresh_out(tx, item_id).await? {
        return state_from_log(tx, item_id).await;
    }
    let before: Option<String> = sqlx::query_scalar("SELECT kind FROM item_events WHERE item_id = $1 AND kind <> 'OUT' ORDER BY at DESC, id DESC LIMIT 1")
        .bind(item_id)
        .fetch_optional(&mut *tx)
        .await?;
    let (state, kind) = if before.as_deref() == Some("LOW") { (Stock::Low, "LOW") } else { (Stock::Stocked, "HAVE") };
    if set_state(tx, item_id, state).await? {
        record(tx, item_id, kind, Source::App, None, who).await?;
    }
    Ok(())
}

/// Drop the item's newest event if it is a pantry mark (or run-out) from the last few
/// minutes: a change of mind replaces it rather than adding to the history.
async fn forget_fresh_mark(tx: &mut PgConnection, item_id: Uuid) -> AppResult<bool> {
    let forgotten =
        sqlx::query(&format!("DELETE FROM item_events WHERE kind IN ('OUT', 'LOW', 'HAVE') AND at > now() - interval '{UNDO_WINDOW}' AND id = {LATEST}"))
            .bind(item_id)
            .execute(tx)
            .await?
            .rows_affected();
    Ok(forgotten > 0)
}

/// Drop the item's newest event if it is an OUT from the last few minutes.
async fn forget_fresh_out(tx: &mut PgConnection, item_id: Uuid) -> AppResult<bool> {
    let forgotten = sqlx::query(&format!("DELETE FROM item_events WHERE kind = 'OUT' AND at > now() - interval '{UNDO_WINDOW}' AND id = {LATEST}"))
        .bind(item_id)
        .execute(tx)
        .await?
        .rows_affected();
    Ok(forgotten > 0)
}

async fn latest_kind(tx: &mut PgConnection, item_id: Uuid) -> AppResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT kind FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1").bind(item_id).fetch_optional(tx).await?)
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

async fn record(tx: &mut PgConnection, item_id: Uuid, kind: &str, source: Source, list_id: Option<Uuid>, who: &str) -> AppResult<()> {
    sqlx::query("INSERT INTO item_events (item_id, kind, source, list_id, who) VALUES ($1, $2, $3, $4, $5)")
        .bind(item_id)
        .bind(kind)
        .bind(source.as_str())
        .bind(list_id)
        .bind(who)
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
/// A new line gets `quantity`, else the item's usual quantity.
async fn put_on_list(tx: &mut PgConnection, list_id: Uuid, item_id: Uuid, source: Source, who: &str, quantity: Option<i32>) -> AppResult<(&'static str, Uuid)> {
    let existing: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT id, checked FROM list_entries WHERE list_id = $1 AND item_id = $2").bind(list_id).bind(item_id).fetch_optional(&mut *tx).await?;
    let outcome = match existing {
        Some((id, false)) => {
            // Someone else asked for it too: a new row version, so an earlier add is no longer "as it was left".
            sqlx::query("UPDATE list_entries SET quantity = quantity WHERE id = $1").bind(id).execute(&mut *tx).await?;
            if let Some(quantity) = quantity {
                sqlx::query("UPDATE list_entries SET quantity = $2 WHERE id = $1").bind(id).bind(quantity).execute(&mut *tx).await?;
            }
            ("already_on_list", id)
        }
        Some((id, true)) => {
            sqlx::query(
                "UPDATE list_entries SET checked = FALSE, checked_at = NULL, checked_by = '', added_at = now(), added_by = $2,
                        quantity = COALESCE($3, quantity) WHERE id = $1",
            )
            .bind(id)
            .bind(who)
            .bind(quantity)
            .execute(&mut *tx)
            .await?;
            ("added", id)
        }
        None => {
            let id: Uuid = sqlx::query_scalar(
                // Two phones (or a phone and a voice) can add the same thing at the same instant: both see no line, both insert.
                // The second waits for the first and then lands here, on the line that is now there, instead of failing on the unique key.
                "INSERT INTO list_entries (list_id, item_id, added_by, quantity)
                 SELECT $1, $2, $3, COALESCE($4, usual_quantity) FROM items WHERE id = $2
                 ON CONFLICT (list_id, item_id) DO UPDATE SET quantity = COALESCE($4, list_entries.quantity) RETURNING id",
            )
            .bind(list_id)
            .bind(item_id)
            .bind(who)
            .bind(quantity)
            .fetch_one(&mut *tx)
            .await?;
            ("added", id)
        }
    };
    if set_state(tx, item_id, Stock::Out).await? {
        record(tx, item_id, "OUT", source, Some(list_id), who).await?;
    }
    Ok(outcome)
}

/// "I'm out of X": find X in the catalog (or create it under Other) and list it.
/// It goes on `named` if a list was named, else the item's usual list, else `fallback`.
pub async fn add(
    db: &PgPool,
    named: Option<&ListSummary>,
    fallback: &ListSummary,
    raw: &str,
    quantity: Option<i32>,
    source: Source,
    who: &str,
) -> AppResult<Added> {
    if quantity.is_some_and(|q| !(1..=99).contains(&q)) {
        return Err(AppError::Invalid("quantity must be 1-99"));
    }
    let variants = names::variants(raw);
    let mut tx = db.begin().await?;
    let found = if matches!(source, Source::Voice) { find_heard(&mut tx, raw).await? } else { find_item(&mut tx, raw).await? };
    let mut known = found.is_some();
    let usual: Option<ListSummary> = match (named, &found) {
        (None, Some((_, _, Some(usual_id)))) => sqlx::query_as("SELECT id, name FROM lists WHERE id = $1").bind(usual_id).fetch_optional(&mut *tx).await?,
        _ => None,
    };
    let list = named.or(usual.as_ref()).unwrap_or(fallback);
    let item_id = match found {
        Some((id, _, _)) => id,
        None => {
            let (id, made) = new_item(&mut tx, raw, &variants[0]).await?;
            // Two requests for the same new name at once: the loser lands on the winner's item, which is not new to it.
            known |= !made;
            id
        }
    };
    // An Undo may be taking this item's line off right now: wait for it, then add.
    lock_item(&mut tx, item_id).await?;
    let (result, entry_id) = put_on_list(&mut tx, list.id, item_id, source, who, quantity).await?;
    let item: Entry = sqlx::query_as(&format!("{} WHERE e.id = $1", entry_sql("e.list_id"))).bind(entry_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Added { result, list: list.name.clone(), item, known })
}

/// The item for a new name, and whether THIS call made it (`false`: a simultaneous request made it first and this
/// one found it; xmax is 0 only on a fresh insert).
async fn new_item(tx: &mut PgConnection, raw: &str, key: &str) -> AppResult<(Uuid, bool)> {
    let aisle = guess_aisle(tx, raw).await?;
    Ok(sqlx::query_as(
        "INSERT INTO items (name, name_key, aisle_id)
         VALUES ($1, $2, COALESCE($3, (SELECT id FROM aisles WHERE name = 'Other')))
         ON CONFLICT (name_key) DO UPDATE SET name_key = EXCLUDED.name_key RETURNING id, (xmax = 0) AS made",
    )
    .bind(names::display(raw))
    .bind(key)
    .bind(aisle)
    .fetch_one(&mut *tx)
    .await?)
}

/// "Keep it in the Pantry": the catalog item by that name (or a new one) becomes a staple.
/// Its stock is left as it is (Unknown for a new one) until someone says.
pub async fn keep(db: &PgPool, raw: &str) -> AppResult<Staple> {
    let mut tx = db.begin().await?;
    let item_id = match find_item(&mut tx, raw).await? {
        Some((id, _, _)) => id,
        None => new_item(&mut tx, raw, &names::variants(raw)[0]).await?.0,
    };
    sqlx::query("UPDATE items SET is_staple = true WHERE id = $1").bind(item_id).execute(&mut *tx).await?;
    let staple = sqlx::query_as(&format!("{STAPLE} WHERE i.id = $1")).bind(item_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(staple)
}

const STAPLE: &str = "SELECT i.id, i.name, a.name AS aisle, a.position AS aisle_pos,
        COALESCE(c.name, 'Other') AS category, COALESCE(c.position, 999) AS category_pos, i.category_id,
        i.stock_state AS state, i.usual_list_id, i.usual_list_ids, i.is_staple AS staple, i.usual_quantity
 FROM items i JOIN aisles a ON a.id = i.aisle_id
 LEFT JOIN categories c ON c.id = COALESCE(i.category_id, a.category_id, (SELECT id FROM categories WHERE name = 'Other'))";

/// The words of a name as the guess sees them: lower case, plural "s" off, filler dropped.
fn guess_words(raw: &str) -> Vec<String> {
    const SKIP: [&str; 8] = ["the", "and", "for", "with", "big", "small", "large", "some"];
    names::key(raw)
        .split(' ')
        .map(|w| w.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
        .map(|w| if w.len() > 3 { w.trim_end_matches('s').to_string() } else { w })
        .filter(|w| w.len() >= 3 && !SKIP.contains(&w.as_str()))
        .collect()
}

/// The phrases a name teaches or is looked up by: its last two words, then its last word.
fn lesson_phrases(words: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if words.len() >= 2 {
        out.push(words[words.len() - 2..].join(" "));
    }
    if let Some(last) = words.last() {
        out.push(last.clone());
    }
    out
}

/// Someone moved an item to an aisle by hand: things named like it go there from now on.
async fn teach(tx: &mut PgConnection, name: &str, aisle_id: Uuid) -> AppResult<()> {
    for phrase in lesson_phrases(&guess_words(name)) {
        sqlx::query(
            "INSERT INTO aisle_lessons (phrase, aisle_id) VALUES ($1, $2)
             ON CONFLICT (phrase) DO UPDATE SET aisle_id = EXCLUDED.aisle_id, taught_at = now()",
        )
        .bind(&phrase)
        .bind(aisle_id)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Two words that settle it before any single word does.
const AISLE_PAIRS: &[(&str, &str, &str)] = &[
    ("cat", "food", "Pets"),
    ("dog", "food", "Pets"),
    ("cat", "treat", "Pets"),
    ("dog", "treat", "Pets"),
    ("dish", "soap", "Cleaning"),
    ("hand", "soap", "Personal care"),
    ("trash", "bag", "Cleaning"),
    ("paper", "towel", "Paper goods"),
    ("paper", "plate", "Paper goods"),
    ("hot", "dog", "Deli"),
];

/// Words that say which aisle a thing belongs in, whatever else its name says.
/// Checked from the last word back, since the last word is usually what the thing is
/// ("dish soap" is soap; "frozen" and "canned" up front win outright).
const AISLE_WORDS: &[(&str, &str)] = &[
    ("frozen", "Frozen"),
    ("canned", "Cans & jars"),
    ("bleach", "Cleaning"),
    ("cleaner", "Cleaning"),
    ("disinfectant", "Cleaning"),
    ("wipe", "Cleaning"),
    ("sponge", "Cleaning"),
    ("scrubber", "Cleaning"),
    ("trash", "Cleaning"),
    ("garbage", "Cleaning"),
    ("dish", "Cleaning"),
    ("dishwasher", "Cleaning"),
    ("swiffer", "Cleaning"),
    ("mop", "Cleaning"),
    ("detergent", "Laundry"),
    ("softener", "Laundry"),
    ("laundry", "Laundry"),
    ("dryer", "Laundry"),
    ("stain", "Laundry"),
    ("tissue", "Paper goods"),
    ("napkin", "Paper goods"),
    ("towel", "Paper goods"),
    ("toilet", "Paper goods"),
    ("foil", "Paper goods"),
    ("plastic", "Paper goods"),
    ("ziploc", "Paper goods"),
    ("parchment", "Paper goods"),
    ("shampoo", "Personal care"),
    ("conditioner", "Personal care"),
    ("soap", "Personal care"),
    ("deodorant", "Personal care"),
    ("lotion", "Personal care"),
    ("toothpaste", "Personal care"),
    ("toothbrush", "Personal care"),
    ("floss", "Personal care"),
    ("mouthwash", "Personal care"),
    ("razor", "Personal care"),
    ("sunscreen", "Personal care"),
    ("tampon", "Personal care"),
    ("medicine", "Pharmacy"),
    ("vitamin", "Pharmacy"),
    ("ibuprofen", "Pharmacy"),
    ("tylenol", "Pharmacy"),
    ("advil", "Pharmacy"),
    ("bandage", "Pharmacy"),
    ("allergy", "Pharmacy"),
    ("cough", "Pharmacy"),
    ("litter", "Pets"),
    ("kibble", "Pets"),
    ("dressing", "Condiments"),
    ("relish", "Condiments"),
    ("pickle", "Condiments"),
    ("cereal", "Breakfast & spreads"),
    ("oatmeal", "Breakfast & spreads"),
    ("syrup", "Breakfast & spreads"),
    ("jelly", "Breakfast & spreads"),
    ("pancake", "Breakfast & spreads"),
    ("chip", "Snacks"),
    ("cracker", "Snacks"),
    ("juice", "Drinks"),
    ("soda", "Drinks"),
    ("seltzer", "Drinks"),
    ("coffee", "Drinks"),
    ("tea", "Drinks"),
    ("cheese", "Dairy"),
    ("yogurt", "Dairy"),
    ("milk", "Dairy"),
    ("creamer", "Dairy"),
    ("sauce", "Sauces"),
    ("seasoning", "Spices"),
    ("spice", "Spices"),
];

/// A brand-new item's aisle: what moving things by hand has taught it (`teach`), else a telling word in its name (see `AISLE_WORDS`), else the
/// aisle of catalog items that share its words ("chicken thighs" goes where "Chicken
/// Breast" is; whole words only, so "cat" is not "catfish"), the last word counting
/// double. None (so Other) if nothing matches.
async fn guess_aisle(tx: &mut PgConnection, raw: &str) -> AppResult<Option<Uuid>> {
    let words = guess_words(raw);
    // What this household taught it comes first.
    let phrases = lesson_phrases(&words);
    if !phrases.is_empty() {
        let taught: Option<Uuid> = sqlx::query_scalar("SELECT aisle_id FROM aisle_lessons WHERE phrase = ANY($1) ORDER BY array_position($1, phrase) LIMIT 1")
            .bind(&phrases)
            .fetch_optional(&mut *tx)
            .await?;
        if taught.is_some() {
            return Ok(taught);
        }
    }
    let told = |w: &String| AISLE_WORDS.iter().find(|(k, _)| k == w).map(|(_, a)| *a);
    let pair = words.windows(2).rev().find_map(|p| AISLE_PAIRS.iter().find(|(a, b, _)| p[0] == *a && p[1] == *b).map(|(_, _, aisle)| *aisle));
    let by_word = words.first().and_then(|w| told(w).filter(|a| *a == "Frozen" || *a == "Cans & jars")).or(pair).or_else(|| words.iter().rev().find_map(told));
    if let Some(aisle) = by_word {
        let id: Option<Uuid> = sqlx::query_scalar("SELECT id FROM aisles WHERE name = $1").bind(aisle).fetch_optional(&mut *tx).await?;
        if id.is_some() {
            return Ok(id);
        }
    }
    if words.is_empty() {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT i.aisle_id FROM items i JOIN aisles a ON a.id = i.aisle_id, unnest($1::text[]) WITH ORDINALITY w(word, n)
         WHERE a.name <> 'Other' AND i.name_key ~ ('\\m' || w.word || '(e?s)?\\M')
         GROUP BY i.aisle_id ORDER BY sum(CASE WHEN w.n = $2 THEN 2 ELSE 1 END) DESC, count(*) DESC LIMIT 1",
    )
    .bind(&words)
    .bind(words.len() as i64)
    .fetch_optional(tx)
    .await?)
}

/// In the cart means it is coming home; taking it back out means we still need it.
/// Ticking also means whoever did it is in that store for the next hour.
/// `at` is the store it was ticked in, when that is not the line's own list (a line from
/// another store's list that can be bought here too): the purchase and "shopping" are
/// put down to that store. The line itself stays on its own list.
pub async fn set_checked(db: &PgPool, entry_id: Uuid, checked: bool, who: &str, at: Option<Uuid>) -> AppResult<()> {
    let mut tx = db.begin().await?;
    lock_entry_item(&mut tx, entry_id).await?;
    let changed: Option<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE list_entries SET checked = $2, checked_at = CASE WHEN $2 THEN now() END, checked_by = CASE WHEN $2 THEN $3 ELSE '' END
         WHERE id = $1 AND checked <> $2 RETURNING item_id, list_id",
    )
    .bind(entry_id)
    .bind(checked)
    .bind(who)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((item_id, list_id)) = changed else {
        // Either already in that state (a repeated tap or a replayed change) or gone.
        return require(&mut tx, "list_entries", entry_id, "no such entry").await;
    };
    let list_id = match at {
        Some(at) => sqlx::query_scalar("SELECT id FROM lists WHERE id = $1").bind(at).fetch_optional(&mut *tx).await?.unwrap_or(list_id),
        None => list_id,
    };
    if checked {
        // Typed in at the store and put straight in the cart: we never ran out of it.
        // A receipt already logged this very trip (its BOUGHT is the item's newest event, before any fresh run-out is dropped): the tick adds nothing.
        let covered = receipt_has_it(&mut tx, item_id).await?;
        forget_fresh_out(&mut tx, item_id).await?;
        set_state(&mut tx, item_id, Stock::Stocked).await?;
        if !covered {
            record(&mut tx, item_id, "BOUGHT", Source::App, Some(list_id), who).await?;
        }
        // Bought here, so it is no longer needed from the other store.
        sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND id <> $2 AND NOT checked").bind(item_id).bind(entry_id).execute(&mut *tx).await?;
        if !who.is_empty() {
            sqlx::query(&format!(
                "INSERT INTO shopping (who, list_id, until) VALUES ($1, $2, now() + interval '{SHOPPING_FOR}')
                 ON CONFLICT (who) DO UPDATE SET until = EXCLUDED.until, list_id = EXCLUDED.list_id,
                     since = CASE WHEN shopping.list_id = EXCLUDED.list_id AND shopping.until > now() THEN shopping.since ELSE now() END"
            ))
            .bind(who)
            .bind(list_id)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        // An un-check is an undo, not a new run-out: take the purchase back out of the log.
        // (never a receipt's purchase: that one is taken back with the receipt)
        sqlx::query(&format!("DELETE FROM item_events WHERE kind = 'BOUGHT' AND source <> 'receipt' AND id = {LATEST}"))
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        // Back on the list with no run-out on record (it was bought on the spot): it is one now.
        if latest_kind(&mut tx, item_id).await?.as_deref() != Some("OUT") {
            record(&mut tx, item_id, "OUT", Source::App, Some(list_id), who).await?;
        }
        state_from_log(&mut tx, item_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Removing an entry that is already gone is fine (the other phone got there first).
/// Clearing a bought item just tidies the list; removing an unbought one may be an undo.
pub async fn delete_entry(db: &PgPool, entry_id: Uuid, who: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    lock_entry_item(&mut tx, entry_id).await?;
    let gone: Option<(Uuid, bool)> =
        sqlx::query_as("DELETE FROM list_entries WHERE id = $1 RETURNING item_id, checked").bind(entry_id).fetch_optional(&mut *tx).await?;
    if let Some((item_id, false)) = gone {
        after_unlisted(&mut tx, item_id, who).await?;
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
    let found = sqlx::query("UPDATE list_entries SET quantity = COALESCE($2, quantity), note = COALESCE($3, note) WHERE id = $1")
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
            sqlx::query("DELETE FROM list_entries WHERE id = $1 AND list_id <> $2").bind(entry_id).bind(list_id).execute(&mut *tx).await?;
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
        let taken: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE name_key = $1 AND id <> $2)").bind(&key).bind(item_id).fetch_one(&mut *tx).await?;
        if taken {
            return Err(AppError::Invalid("there is already an item with that name"));
        }
        sqlx::query("UPDATE items SET name = $2, name_key = $3 WHERE id = $1").bind(item_id).bind(name).bind(&key).execute(&mut *tx).await?;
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
        let name: String = sqlx::query_scalar("SELECT name FROM items WHERE id = $1").bind(item_id).fetch_one(&mut *tx).await?;
        teach(&mut tx, &name, aisle_id).await?;
    }
    if let Some(staple) = patch.staple {
        sqlx::query("UPDATE items SET is_staple = $2 WHERE id = $1").bind(item_id).bind(staple).execute(&mut *tx).await?;
    }
    if let Some(quantity) = patch.usual_quantity {
        if !(1..=99).contains(&quantity) {
            return Err(AppError::Invalid("quantity must be 1-99"));
        }
        sqlx::query("UPDATE items SET usual_quantity = $2 WHERE id = $1").bind(item_id).bind(quantity).execute(&mut *tx).await?;
        // Anything still to buy gets at least that many.
        sqlx::query("UPDATE list_entries SET quantity = GREATEST(quantity, $2) WHERE item_id = $1 AND NOT checked")
            .bind(item_id)
            .bind(quantity)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(category) = patch.category_id {
        let set = sqlx::query("UPDATE items SET category_id = $2 WHERE id = $1 AND ($2 IS NULL OR EXISTS (SELECT 1 FROM categories WHERE id = $2))")
            .bind(item_id)
            .bind(category)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if set == 0 {
            return Err(AppError::NotFound("no such category"));
        }
    }
    if let Some(stores) = patch.usual_list_ids.or(patch.usual_list_id.map(|one| one.into_iter().collect())) {
        let mut ids: Vec<Uuid> = Vec::new();
        for id in stores {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let known: i64 = sqlx::query_scalar("SELECT count(*) FROM lists WHERE id = ANY($1)").bind(&ids).fetch_one(&mut *tx).await?;
        if known as usize != ids.len() {
            return Err(AppError::NotFound("no such list"));
        }
        sqlx::query("UPDATE items SET usual_list_ids = $2, usual_list_id = ($2::uuid[])[1] WHERE id = $1").bind(item_id).bind(&ids).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn pantry(db: &PgPool) -> AppResult<Vec<Staple>> {
    Ok(sqlx::query_as(&format!("{STAPLE} WHERE i.is_staple OR i.stock_state = 'LOW' ORDER BY a.position, i.name")).fetch_all(db).await?)
}

/// Pantry tap. OUT also puts it on its usual list (else `default_list`); the others take it
/// off every list. A change of mind within minutes replaces the last mark instead of adding
/// to the history (Out then straight back to Have leaves no run-out). UNKNOWN is only an undo.
pub async fn set_stock(db: &PgPool, item_id: Uuid, state: Stock, default_list: &ListSummary, who: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    set_stock_in(&mut tx, item_id, state, default_list.id, Source::Pantry, who).await?;
    tx.commit().await?;
    Ok(())
}

async fn set_stock_in(tx: &mut PgConnection, item_id: Uuid, state: Stock, default_list: Uuid, source: Source, who: &str) -> AppResult<()> {
    let found: Option<(Option<Uuid>,)> = sqlx::query_as("SELECT usual_list_id FROM items WHERE id = $1").bind(item_id).fetch_optional(&mut *tx).await?;
    let Some((usual,)) = found else {
        return Err(AppError::NotFound("no such item"));
    };
    lock_item(&mut *tx, item_id).await?;
    if forget_fresh_mark(&mut *tx, item_id).await? {
        state_from_log(&mut *tx, item_id).await?;
    }
    if state != Stock::Out {
        sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked").bind(item_id).execute(&mut *tx).await?;
    }
    match state {
        Stock::Out => {
            put_on_list(&mut *tx, usual.unwrap_or(default_list), item_id, source, who, None).await?;
        }
        Stock::Stocked | Stock::Low => {
            if set_state(&mut *tx, item_id, state).await? {
                let kind = if state == Stock::Low { "LOW" } else { "HAVE" };
                record(&mut *tx, item_id, kind, source, None, who).await?;
            }
        }
        Stock::Unknown => {}
    }
    Ok(())
}

/// "Bought it" for something that was not on a list (or was, and nobody checked it off),
/// or "we have it" said on purpose (it resets the item's clock even if it was already Have).
/// A repeat within minutes is the same one.
pub async fn restock(db: &PgPool, item_id: Uuid, how: Restock, source: Source, who: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    restock_in(&mut tx, item_id, how, source, who).await?;
    tx.commit().await?;
    Ok(())
}

async fn restock_in(tx: &mut PgConnection, item_id: Uuid, how: Restock, source: Source, who: &str) -> AppResult<()> {
    let kind = if how == Restock::Bought { "BOUGHT" } else { "HAVE" };
    require(&mut *tx, "items", item_id, "no such item").await?;
    lock_item(&mut *tx, item_id).await?;
    sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked").bind(item_id).execute(&mut *tx).await?;
    let repeat: bool = sqlx::query_scalar(&format!(
        "SELECT COALESCE((SELECT (kind = $2 AND at > now() - interval '{UNDO_WINDOW}')
                                 OR (kind = 'BOUGHT' AND $2 = 'BOUGHT' AND source = 'receipt' AND at > now() - interval '{RECEIPT_WINDOW}')
                          FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1), FALSE)"
    ))
    .bind(item_id)
    .bind(kind)
    .fetch_one(&mut *tx)
    .await?;
    if !repeat {
        forget_fresh_out(&mut *tx, item_id).await?;
        set_state(&mut *tx, item_id, Stock::Stocked).await?;
        record(&mut *tx, item_id, kind, source, None, who).await?;
    }
    Ok(())
}

/// How far either side of a receipt's time a purchase somebody logged by hand (a list
/// tick-off, "Bought", voice, the assistant) is taken to be the same purchase. A receipt
/// with only a date is placed at noon, so the same-day trip is always inside.
pub const RECEIPT_WINDOW: &str = "1 day";

/// What a receipt line did to the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptBuy {
    /// A BOUGHT event was written (its id), and the list line it ticked off, if the item was on a list.
    Recorded(i64, Option<Uuid>),
    /// That purchase was already logged by a person (the id of that event): nothing changed.
    Covered(i64),
}

/// A purchase read off a receipt, at the receipt's own time. Same rules as every purchase:
/// BOUGHT in the log, the item STOCKED, its unbought list lines gone. Two differences, because
/// a receipt arrives after the fact:
///   * a BOUGHT from a person, or from another receipt (the same trip read twice), within
///     `RECEIPT_WINDOW` of the receipt is the same purchase, so the receipt adds nothing (no
///     second BOUGHT, no change of state);
///   * a receipt older than the item's newest event goes into the history only: a run-out
///     said since means the stock state is already newer than the receipt.
///
/// The caller has matched the item with certainty; this never guesses.
pub async fn bought_from_receipt(tx: &mut PgConnection, item_id: Uuid, at: DateTime<Utc>, list_id: Option<Uuid>) -> AppResult<ReceiptBuy> {
    require(&mut *tx, "items", item_id, "no such item").await?;
    lock_item(&mut *tx, item_id).await?;
    // A purchase is never in the future (a date-only receipt is read as noon): a later event would be hidden behind it.
    let at = at.min(Utc::now());
    let covered: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT id FROM item_events
          WHERE item_id = $1 AND kind = 'BOUGHT'
            AND at BETWEEN $2 - interval '{RECEIPT_WINDOW}' AND $2 + interval '{RECEIPT_WINDOW}'
          ORDER BY abs(extract(epoch FROM at - $2)), id LIMIT 1"
    ))
    .bind(item_id)
    .bind(at)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = covered {
        return Ok(ReceiptBuy::Covered(id));
    }
    let newest: Option<DateTime<Utc>> = sqlx::query_scalar("SELECT max(at) FROM item_events WHERE item_id = $1").bind(item_id).fetch_one(&mut *tx).await?;
    let id: i64 =
        sqlx::query_scalar("INSERT INTO item_events (item_id, kind, source, list_id, who, at) VALUES ($1, 'BOUGHT', 'receipt', $2, '', $3) RETURNING id")
            .bind(item_id)
            .bind(list_id)
            .bind(at)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query("UPDATE items SET last_bought_at = (SELECT max(at) FROM item_events WHERE item_id = $1 AND kind = 'BOUGHT') WHERE id = $1")
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    let mut ticked = None;
    if newest.is_none_or(|n| at >= n) {
        ticked = tick_for_receipt(&mut *tx, item_id, list_id).await?;
        set_state(&mut *tx, item_id, Stock::Stocked).await?;
    }
    Ok(ReceiptBuy::Recorded(id, ticked))
}

/// One purchase at a time per item: a receipt, a tick-off and a "Bought" that arrive together
/// (the same trip from two sources, two phones) see each other instead of both writing.
/// Take it before touching the item's row or its list lines: two callers that take them in a
/// different order wait for each other, and Postgres ends one of them.
pub(crate) async fn lock_item(tx: &mut PgConnection, item_id: Uuid) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 33))").bind(item_id.to_string()).execute(tx).await?;
    Ok(())
}

/// `lock_item` for the item a list line is for. A line that is gone locks nothing.
async fn lock_entry_item(tx: &mut PgConnection, entry_id: Uuid) -> AppResult<()> {
    let item: Option<Uuid> = sqlx::query_scalar("SELECT item_id FROM list_entries WHERE id = $1").bind(entry_id).fetch_optional(&mut *tx).await?;
    match item {
        Some(item) => lock_item(tx, item).await,
        None => Ok(()),
    }
}

/// The item's newest event is a purchase a receipt logged within `RECEIPT_WINDOW`: a tick-off or "Bought" now is that trip.
async fn receipt_has_it(tx: &mut PgConnection, item_id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT COALESCE((SELECT kind = 'BOUGHT' AND source = 'receipt' AND at > now() - interval '{RECEIPT_WINDOW}'
                          FROM item_events WHERE item_id = $1 ORDER BY at DESC, id DESC LIMIT 1), FALSE)"
    ))
    .bind(item_id)
    .fetch_one(tx)
    .await?)
}

/// A purchase from a receipt ticks the item's list line (the one on the receipt's store first) like a tick-off
/// does, and drops its unticked twins on other lists. Returns the line it ticked.
async fn tick_for_receipt(tx: &mut PgConnection, item_id: Uuid, list_id: Option<Uuid>) -> AppResult<Option<Uuid>> {
    let entry: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM list_entries WHERE item_id = $1 AND NOT checked ORDER BY (list_id IS NOT DISTINCT FROM $2) DESC, added_at LIMIT 1")
            .bind(item_id)
            .bind(list_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(entry) = entry else { return Ok(None) };
    sqlx::query("UPDATE list_entries SET checked = TRUE, checked_at = now() WHERE id = $1").bind(entry).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND id <> $2 AND NOT checked").bind(item_id).bind(entry).execute(&mut *tx).await?;
    Ok(Some(entry))
}

/// Take back one purchase a receipt logged: the event goes, the list line it ticked is unticked and the
/// item's state follows what is left in its history. A line someone else un-ticked or removed meanwhile is left alone.
/// False when there was nothing to take back (the event is gone, or it was not a receipt's but a person's tick-off).
pub async fn undo_receipt_purchase(tx: &mut PgConnection, item_id: Uuid, event_id: i64, entry: Option<Uuid>) -> AppResult<bool> {
    lock_item(&mut *tx, item_id).await?;
    let gone = sqlx::query("DELETE FROM item_events WHERE id = $1 AND source = 'receipt'").bind(event_id).execute(&mut *tx).await?.rows_affected();
    if gone == 0 {
        return Ok(false);
    }
    if let Some(entry) = entry {
        sqlx::query("UPDATE list_entries SET checked = FALSE, checked_at = NULL WHERE id = $1 AND checked").bind(entry).execute(&mut *tx).await?;
    }
    state_from_log(&mut *tx, item_id).await?;
    Ok(true)
}

/// An item for a name a person typed in the receipt review: the one that exists (exact name or plural), else a new one
/// with a guessed aisle. Returns its id and whether it was made now.
pub async fn item_for_receipt(tx: &mut PgConnection, raw: &str) -> AppResult<(Uuid, bool)> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().count() > 120 || raw.chars().any(char::is_control) {
        return Err(AppError::Invalid("item must be 1-120 characters"));
    }
    if let Some((id, _, _)) = find_item(&mut *tx, raw).await? {
        return Ok((id, false));
    }
    let (id, _) = new_item(&mut *tx, raw, &names::variants(raw)[0]).await?;
    Ok((id, true))
}

/// Catalog items for the receipt review's "choose an item": names, plurals and prefixes; no query = the most bought.
pub async fn search_items(db: &PgPool, q: &str) -> AppResult<Vec<(Uuid, String)>> {
    let key = names::key(q);
    if key.is_empty() {
        return Ok(sqlx::query_as(
            "SELECT i.id, i.name FROM items i LEFT JOIN item_events e ON e.item_id = i.id AND e.kind = 'BOUGHT' GROUP BY i.id ORDER BY count(e.id) DESC, i.name LIMIT 20",
        )
        .fetch_all(db)
        .await?);
    }
    let like = format!("%{}%", key.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    Ok(sqlx::query_as(
        "SELECT id, name FROM items WHERE name_key LIKE $1 OR name_key = ANY($2)
          ORDER BY (name_key = $3) DESC, (name_key LIKE $3 || '%') DESC, length(name_key), name LIMIT 20",
    )
    .bind(like)
    .bind(names::variants(&key))
    .bind(&key)
    .fetch_all(db)
    .await?)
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
    let Some((id, name)) = item_by_name(db, raw).await? else {
        return Ok(None);
    };
    set_stock(db, id, state, default_list, "").await?;
    Ok(Some(name))
}

/// Voice "we bought X": a purchase. Returns the item's name, or None if it is not in the catalog.
pub async fn bought_by_name(db: &PgPool, raw: &str) -> AppResult<Option<String>> {
    let Some((id, name)) = item_by_name(db, raw).await? else {
        return Ok(None);
    };
    restock(db, id, Restock::Bought, Source::Voice, "").await?;
    Ok(Some(name))
}

/// Every item's lookup key (for checking words of a spoken list against the catalog). Read-only.
pub async fn item_keys(db: &PgPool) -> AppResult<std::collections::HashSet<String>> {
    let keys: Vec<String> = sqlx::query_scalar("SELECT name_key FROM items").fetch_all(db).await?;
    Ok(keys.into_iter().collect())
}

/// Does voice know an item by this heard name? Read-only.
pub async fn heard_known(db: &PgPool, raw: &str) -> AppResult<bool> {
    Ok(item_by_name(db, raw).await?.is_some())
}

async fn item_by_name(db: &PgPool, raw: &str) -> AppResult<Option<(Uuid, String)>> {
    let mut conn = db.acquire().await?;
    Ok(find_heard(&mut conn, raw).await?.map(|(id, name, _)| (id, name)))
}

/// What voice "do we have X?" needs: the item's name, its stock state, and the
/// first list it is waiting on (if any). Read-only. None if it is not in the catalog.
pub struct Look {
    pub name: String,
    pub state: String,
    pub on_list: Option<String>,
}

pub async fn look_by_name(db: &PgPool, raw: &str) -> AppResult<Option<Look>> {
    let mut conn = db.acquire().await?;
    let Some((id, name, _)) = find_heard(&mut conn, raw).await? else {
        return Ok(None);
    };
    let state: String = sqlx::query_scalar("SELECT stock_state FROM items WHERE id = $1").bind(id).fetch_one(&mut *conn).await?;
    let on_list: Option<String> = sqlx::query_scalar(
        "SELECT l.name FROM list_entries e JOIN lists l ON l.id = e.list_id
         WHERE e.item_id = $1 AND NOT e.checked ORDER BY l.position, l.name LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(Some(Look { name, state, on_list }))
}

/// Voice "what's running low?": names marked Low, and names marked Out, A-Z.
pub async fn low_and_out(db: &PgPool) -> AppResult<(Vec<String>, Vec<String>)> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT name, stock_state FROM items WHERE stock_state IN ('LOW', 'OUT') ORDER BY lower(name)").fetch_all(db).await?;
    let pick = |state: &str| rows.iter().filter(|(_, s)| s == state).map(|(n, _)| n.clone()).collect();
    Ok((pick("LOW"), pick("OUT")))
}

/// Voice "take X off the list" (or off one list). Returns (name, whether anything was removed).
pub async fn remove_by_name(db: &PgPool, raw: &str, list_id: Option<Uuid>) -> AppResult<Option<(String, bool)>> {
    let mut tx = db.begin().await?;
    let Some((id, name, _)) = find_heard(&mut tx, raw).await? else {
        return Ok(None);
    };
    let mut removed = sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked AND ($2::uuid IS NULL OR list_id = $2)")
        .bind(id)
        .bind(list_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if removed == 0 {
        if let Some(list_id) = list_id {
            removed = remove_shown_here(&mut tx, id, list_id).await?;
        }
    }
    if removed > 0 {
        after_unlisted(&mut tx, id, "").await?;
    }
    tx.commit().await?;
    Ok(Some((name, removed > 0)))
}

/// Not on that list itself, but read out there (on another store's list, and it can be
/// bought at this one): taking it off "this" list takes that line off.
async fn remove_shown_here(tx: &mut PgConnection, item_id: Uuid, list_id: Uuid) -> AppResult<u64> {
    Ok(sqlx::query(&format!("DELETE FROM list_entries e USING items i WHERE i.id = e.item_id AND e.item_id = $1 AND NOT e.checked AND {}", sold_at(2)))
        .bind(item_id)
        .bind(list_id)
        .execute(tx)
        .await?
        .rows_affected())
}

/// What voice "move X to the Y list" did.
#[derive(Debug, PartialEq)]
pub enum Moved {
    /// Not in the catalog.
    Unknown,
    /// Was on no list, so it was put on this one.
    Added(String),
    /// Moved from the named list.
    Moved { name: String, from: String },
    /// Already there (any other open lines for it were dropped).
    Already(String),
}

/// Voice "move X to the Y list": the item ends up waiting on that list only.
pub async fn move_by_name(db: &PgPool, raw: &str, to: &ListSummary, who: &str) -> AppResult<Moved> {
    let mut tx = db.begin().await?;
    let Some((id, name, _)) = find_heard(&mut tx, raw).await? else {
        return Ok(Moved::Unknown);
    };
    let open: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT e.id, e.list_id, l.name FROM list_entries e JOIN lists l ON l.id = e.list_id
         WHERE e.item_id = $1 AND NOT e.checked ORDER BY l.position, l.name",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let done = if open.iter().any(|(_, list, _)| *list == to.id) {
        Moved::Already(name)
    } else if let Some((entry, _, from)) = open.first() {
        // A checked line already on the target list would block the move: drop it first.
        sqlx::query("DELETE FROM list_entries WHERE list_id = $1 AND item_id = $2 AND checked").bind(to.id).bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE list_entries SET list_id = $2 WHERE id = $1").bind(entry).bind(to.id).execute(&mut *tx).await?;
        Moved::Moved { name, from: from.clone() }
    } else {
        put_on_list(&mut tx, to.id, id, Source::Voice, who, None).await?;
        Moved::Added(name)
    };
    sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked AND list_id <> $2").bind(id).bind(to.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(done)
}

/// Voice "clear the Y list": every line comes off it. Returns the names that were
/// still waiting (not checked), A-Z, which are also saved as the set
/// "Cleared from Y" so they can be put back from the app.
pub async fn clear_list(db: &PgPool, list: &ListSummary, who: &str) -> AppResult<Vec<String>> {
    let mut tx = db.begin().await?;
    let gone: Vec<(Uuid, bool, String)> = sqlx::query_as(
        "DELETE FROM list_entries e USING items i WHERE e.list_id = $1 AND i.id = e.item_id
         RETURNING e.item_id, e.checked, i.name",
    )
    .bind(list.id)
    .fetch_all(&mut *tx)
    .await?;
    let mut open = Vec::new();
    for (item_id, checked, name) in gone {
        if !checked {
            after_unlisted(&mut tx, item_id, who).await?;
            open.push(name);
        }
    }
    tx.commit().await?;
    open.sort_by_key(|n| n.to_lowercase());
    if !open.is_empty() {
        save_set(db, &cleared_set(&list.name), &open).await?;
    }
    Ok(open)
}

/// The set a cleared list is saved as.
pub fn cleared_set(list: &str) -> String {
    format!("Cleared from {list}").chars().take(60).collect()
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
         ), spread AS (
            SELECT item_id, ((EXTRACT(EPOCH FROM max(gap) - min(gap)) / 86400) / NULLIF(u.usual_gap, 0))::float8 AS gap_spread
            FROM recent JOIN usual u USING (item_id) WHERE n <= 5 GROUP BY item_id, u.usual_gap
         ), latest AS (
            SELECT item_id, array_agg(at ORDER BY at) AS recent
            FROM (SELECT item_id, at, row_number() OVER (PARTITION BY item_id ORDER BY at DESC) AS n FROM buys) b
            WHERE n <= 8 GROUP BY item_id
         ), seen AS (
            SELECT item_id, max(at) AS at FROM item_events WHERE kind IN ('BOUGHT', 'HAVE') GROUP BY item_id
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
                (EXTRACT(EPOCH FROM now() - s.at) / 86400)::float8 AS days_since_bought,
                sp.gap_spread, COALESCE(l.recent, '{}') AS recent, i.usual_quantity,
                i.stock_state NOT IN ('OUT', 'LOW') AND COALESCE(
                    -- Bought on a steady rhythm and it's about time (but not something we stopped
                    -- buying). Bought or checked on since: the clock starts again.
                    (sp.gap_spread <= 1 AND EXTRACT(EPOCH FROM now() - s.at) / 86400 BETWEEN 0.9 * u.usual_gap AND 3 * u.usual_gap)
                    OR (EXTRACT(EPOCH FROM now() - p.last_out) / 86400 >= 0.8 * c.runs_out_every
                        AND s.at < now() - make_interval(secs => 0.5 * c.runs_out_every * 86400)), FALSE) AS due
         FROM per_item p
         JOIN items i ON i.id = p.item_id
         JOIN aisles a ON a.id = i.aisle_id
         LEFT JOIN gaps g ON g.item_id = p.item_id
         LEFT JOIN cycle c ON c.item_id = p.item_id
         LEFT JOIN usual u ON u.item_id = p.item_id
         LEFT JOIN spread sp ON sp.item_id = p.item_id
         LEFT JOIN latest l ON l.item_id = p.item_id
         LEFT JOIN seen s ON s.item_id = p.item_id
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
        "SELECT i.name, e.kind, e.source, e.who, l.name AS list, e.at
         FROM item_events e JOIN items i ON i.id = e.item_id LEFT JOIN lists l ON l.id = e.list_id
         ORDER BY e.at DESC, e.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?)
}

pub async fn sets(db: &PgPool) -> AppResult<Vec<Set>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.name, array_agg(i.name ORDER BY i.name) AS items
         FROM sets s JOIN set_items x ON x.set_id = s.id JOIN items i ON i.id = x.item_id
         GROUP BY s.id ORDER BY s.name",
    )
    .fetch_all(db)
    .await?)
}

/// Save (or replace) a set under a name. Items that are not in the catalog are skipped.
pub async fn save_set(db: &PgPool, name: &str, items: &[String]) -> AppResult<Set> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(AppError::Invalid("name must be 1-60 characters"));
    }
    let mut tx = db.begin().await?;
    let id: Uuid =
        sqlx::query_scalar("INSERT INTO sets (name, name_key) VALUES ($1, $2) ON CONFLICT (name_key) DO UPDATE SET name = EXCLUDED.name RETURNING id")
            .bind(name)
            .bind(names::key(name))
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query("DELETE FROM set_items WHERE set_id = $1").bind(id).execute(&mut *tx).await?;
    for raw in items {
        if let Some((item_id, _, _)) = find_item(&mut tx, raw).await? {
            sqlx::query("INSERT INTO set_items (set_id, item_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(id).bind(item_id).execute(&mut *tx).await?;
        }
    }
    let set: Set = sqlx::query_as(
        "SELECT s.id, s.name, COALESCE(array_agg(i.name ORDER BY i.name) FILTER (WHERE i.name IS NOT NULL), '{}') AS items
         FROM sets s LEFT JOIN set_items x ON x.set_id = s.id LEFT JOIN items i ON i.id = x.item_id
         WHERE s.id = $1 GROUP BY s.id",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if set.items.is_empty() {
        return Err(AppError::Invalid("a set needs at least one known item"));
    }
    tx.commit().await?;
    Ok(set)
}

pub async fn delete_set(db: &PgPool, id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM sets WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

/// Who is in a store right now.
pub async fn shopping(db: &PgPool) -> AppResult<Vec<Shopper>> {
    Ok(sqlx::query_as(
        "SELECT s.who, s.list_id, l.name AS list, s.since FROM shopping s JOIN lists l ON l.id = s.list_id
         WHERE s.until > now() ORDER BY s.since",
    )
    .fetch_all(db)
    .await?)
}

/// The cart was cleared: that trip is over.
pub async fn done_shopping(db: &PgPool, who: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM shopping WHERE who = $1").bind(who).execute(db).await?;
    Ok(())
}

/// Everything, for a copy kept somewhere else.
pub async fn export(db: &PgPool) -> AppResult<String> {
    Ok(sqlx::query_scalar(
        "SELECT json_build_object(
            'exportedAt', now(),
            'aisles', (SELECT json_agg(a ORDER BY position) FROM aisles a),
            'categories', (SELECT json_agg(c ORDER BY position) FROM categories c),
            'lists', (SELECT json_agg(l ORDER BY position) FROM lists l),
            'items', (SELECT json_agg(i ORDER BY name) FROM items i),
            'entries', (SELECT json_agg(e ORDER BY added_at) FROM list_entries e),
            'events', (SELECT json_agg(v ORDER BY at, id) FROM item_events v),
            'sets', (SELECT json_agg(s) FROM sets s),
            'setItems', (SELECT json_agg(x) FROM set_items x))::text",
    )
    .fetch_one(db)
    .await?)
}

// ---------------------------------------------------------------------------
// Changes asked for by other programs (Kern's assistant, a Shortcut).
//
// A program sends what a person said ("we're out of oat milk") as one change
// with a request id it chose. The name has to match a catalog item exactly
// (plural forms allowed); anything looser comes back as a question with the
// nearest items and changes nothing, so a guess is never applied. The change
// itself goes through the same rules as the voice routes. The same request id
// again returns the first reply and changes nothing.
// ---------------------------------------------------------------------------

/// What happened, in the household's words.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// "We're out of X": it goes on a list and shows Out (as voice "add").
    Out,
    /// "We're running low on X" (as voice "low").
    Low,
    /// "We have X" (as voice "have").
    Have,
    /// "We bought X" (as voice "bought").
    Bought,
}

pub struct Change<'a> {
    pub request_id: &'a str,
    /// The body as received, kept to refuse the same id with a different change.
    pub request: &'a Value,
    pub action: Action,
    /// Catalog id, when the caller already knows it (say, after asking the person).
    pub item_id: Option<Uuid>,
    /// Name as said, when it does not.
    pub item: Option<&'a str>,
    /// Out only: the store named, else the item's usual store, else `default_list`.
    pub list: Option<&'a ListSummary>,
    pub default_list: &'a ListSummary,
    pub quantity: Option<i32>,
    /// Out only: if no item has exactly this name, make one (aisle guessed as for a typed add).
    pub create: bool,
    pub who: &'a str,
}

/// An item as it stands: its coarse state and the lists it is waiting on.
#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ItemNow {
    pub id: Uuid,
    pub name: String,
    pub state: String,
    pub staple: bool,
    pub lists: Vec<String>,
}

const ITEM_NOW: &str = "SELECT i.id, i.name, i.stock_state AS state, i.is_staple AS staple,
        ARRAY(SELECT l.name FROM list_entries e JOIN lists l ON l.id = e.list_id
              WHERE e.item_id = i.id AND NOT e.checked ORDER BY l.position, l.name) AS lists
     FROM items i";

const MAX_CANDIDATES: usize = 5;

enum Found {
    Item(Uuid),
    /// Not exact; these are near.
    Ask(Vec<ItemNow>),
    Unknown,
}

async fn item_now(tx: &mut PgConnection, id: Uuid) -> AppResult<ItemNow> {
    Ok(sqlx::query_as(&format!("{ITEM_NOW} WHERE i.id = $1")).bind(id).fetch_one(tx).await?)
}

/// Exact name (or plural form) first. Otherwise the nearest names, for the caller to
/// ask about: the one that sounds nearly the same, then names whose words all appear
/// in what was said or that contain every word said ("milk" -> Milk, Oat Milk).
async fn match_name(tx: &mut PgConnection, raw: &str) -> AppResult<Found> {
    if let Some((id, _, _)) = find_item(&mut *tx, raw).await? {
        return Ok(Found::Item(id));
    }
    let all: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM items ORDER BY lower(name)").fetch_all(&mut *tx).await?;
    let names: Vec<String> = all.iter().map(|(_, name)| name.clone()).collect();
    let stem = |w: &str| w.trim_end_matches('s').to_string();
    let words = |s: &str| -> Vec<String> { names::spoken(s).split(' ').filter(|w| !w.is_empty()).map(stem).collect() };
    let asked = words(raw);
    let mut picks: Vec<usize> = names::closest(raw, &names).into_iter().collect();
    if !asked.is_empty() {
        for (at, name) in names.iter().enumerate() {
            let have = words(name);
            let near = asked.iter().all(|w| have.contains(w)) || (!have.is_empty() && have.iter().all(|w| asked.contains(w)));
            if near && !picks.contains(&at) {
                picks.push(at);
            }
        }
    }
    picks.truncate(MAX_CANDIDATES);
    if picks.is_empty() {
        return Ok(Found::Unknown);
    }
    // Each statement sees what has been committed by the time it starts. A simultaneous request may have made THIS
    // very item after the exact lookup above missed it and before the listing was read: the listing then holds it
    // as a "near" name and Kern would ask the person "did you mean <the name they just said>?". Whatever is in the
    // listing was committed before the listing was read, so one more exact lookup now finds it (race found by the
    // sprint 2 loop test `the_loser_of_a_simultaneous_create_does_not_report_created`, ~1 in 5 under CPU load).
    if let Some((id, _, _)) = find_item(&mut *tx, raw).await? {
        return Ok(Found::Item(id));
    }
    let mut out = Vec::with_capacity(picks.len());
    for at in picks {
        out.push(item_now(&mut *tx, all[at].0).await?);
    }
    Ok(Found::Ask(out))
}

/// Read only: where an item stands, by id or by name (exact, else the nearest to ask about).
pub async fn look_up(db: &PgPool, item_id: Option<Uuid>, raw: Option<&str>) -> AppResult<Value> {
    let mut conn = db.acquire().await?;
    let found = match (item_id, raw) {
        (Some(id), _) => {
            require(&mut conn, "items", id, "no such item").await?;
            Found::Item(id)
        }
        (None, Some(raw)) => match_name(&mut conn, raw).await?,
        (None, None) => return Err(AppError::Invalid("item or itemId is required")),
    };
    Ok(match found {
        Found::Item(id) => json!({ "outcome": "found", "item": item_now(&mut conn, id).await?, "candidates": [] }),
        Found::Ask(near) => json!({ "outcome": "ask", "item": null, "candidates": near }),
        Found::Unknown => json!({ "outcome": "unknown", "item": null, "candidates": [] }),
    })
}

async fn events_for(tx: &mut PgConnection, item_id: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM item_events WHERE item_id = $1").bind(item_id).fetch_one(tx).await?)
}

/// Make one change, once. Replies:
///   outcome "applied": done. `changed` is false when the item was already that way.
///     `logged` is the net change in history rows: a purchase or change of mind within
///     10 minutes replaces the fresh mark rather than adding one, so it can be 0 or -1.
///   outcome "ask": no item has exactly that name; `candidates` are the nearest. Nothing changed.
///   outcome "unknown": nothing like it in the catalog. Nothing changed.
/// `replayed` is true when this request id was seen before: the reply is the first one
/// and nothing changed this time. Errors are not remembered, so a failed request can be retried.
pub async fn apply_change(db: &PgPool, c: Change<'_>) -> AppResult<Value> {
    if c.quantity.is_some_and(|q| !(1..=99).contains(&q)) {
        return Err(AppError::Invalid("quantity must be 1-99"));
    }
    let mut tx = db.begin().await?;
    if let Some(reply) = claim_request(&mut tx, c.request_id, c.request).await? {
        return Ok(reply);
    }

    let found = match (c.item_id, c.item) {
        (Some(_), Some(_)) => return Err(AppError::BadRequest("send item or itemId, not both")),
        (Some(id), None) => {
            require(&mut tx, "items", id, "no such item").await?;
            Found::Item(id)
        }
        (None, Some(raw)) => match_name(&mut tx, raw).await?,
        (None, None) => return Err(AppError::BadRequest("item or itemId is required")),
    };
    let mut created = false;
    let item_id = match (found, c.item) {
        (Found::Item(id), _) => Some(id),
        // Only a name that matches nothing at all is made. A near name is always a
        // question first, even with create: "dishwashr pods" must not become a twin
        // of Dishwasher Pods.
        (Found::Unknown, Some(raw)) if c.create && c.action == Action::Out => {
            let (id, made) = new_item(&mut tx, raw, &names::variants(raw)[0]).await?;
            // The loser of a simultaneous create did not create it: it reports the winner's item, not "created".
            created = made;
            Some(id)
        }
        (Found::Ask(near), _) => {
            let reply = json!({ "requestId": c.request_id, "replayed": false, "outcome": "ask", "action": c.action,
                                "item": null, "candidates": near });
            return keep_reply(tx, c.request_id, reply).await;
        }
        _ => None,
    };
    let Some(item_id) = item_id else {
        let reply = json!({ "requestId": c.request_id, "replayed": false, "outcome": "unknown", "action": c.action,
                            "item": null, "candidates": [] });
        return keep_reply(tx, c.request_id, reply).await;
    };

    let before = item_now(&mut tx, item_id).await?;
    let logged_before = events_for(&mut tx, item_id).await?;
    let mut list = None;
    let mut line = None;
    match c.action {
        Action::Out => {
            let usual: Option<ListSummary> = match c.list {
                Some(_) => None,
                None => {
                    sqlx::query_as("SELECT l.id, l.name FROM lists l JOIN items i ON i.usual_list_id = l.id WHERE i.id = $1")
                        .bind(item_id)
                        .fetch_optional(&mut *tx)
                        .await?
                }
            };
            let target = c.list.or(usual.as_ref()).unwrap_or(c.default_list);
            // Serialise with ticks and removals of this item while the line is looked at and written.
            lock_item(&mut tx, item_id).await?;
            let was: Option<LineBefore> = sqlx::query_as(
                "SELECT checked, checked_at, checked_by, added_at, added_by, quantity FROM list_entries WHERE list_id = $1 AND item_id = $2 FOR UPDATE",
            )
            .bind(target.id)
            .bind(item_id)
            .fetch_optional(&mut *tx)
            .await?;
            let (_, entry_id) = put_on_list(&mut tx, target.id, item_id, Source::Assistant, c.who, c.quantity).await?;
            let made = match &was {
                None => "added",
                Some(w) if w.checked => "unchecked",
                Some(_) => "already",
            };
            line = Some(made);
            if made != "already" {
                let version: String = sqlx::query_scalar("SELECT xmin::text FROM list_entries WHERE id = $1").bind(entry_id).fetch_one(&mut *tx).await?;
                let kept = MadeLine { entry_id, item_id, version, before: before.state.clone(), was };
                sqlx::query("UPDATE applied_requests SET undo = $2::jsonb WHERE request_id = $1")
                    .bind(c.request_id)
                    .bind(serde_json::to_string(&kept).unwrap_or_default())
                    .execute(&mut *tx)
                    .await?;
            }
            list = Some(target.name.clone());
        }
        Action::Low => set_stock_in(&mut tx, item_id, Stock::Low, c.default_list.id, Source::Assistant, c.who).await?,
        Action::Have => set_stock_in(&mut tx, item_id, Stock::Stocked, c.default_list.id, Source::Assistant, c.who).await?,
        Action::Bought => restock_in(&mut tx, item_id, Restock::Bought, Source::Assistant, c.who).await?,
    }
    let logged = events_for(&mut tx, item_id).await? - logged_before;
    let after = item_now(&mut tx, item_id).await?;
    let changed = created || logged != 0 || after.state != before.state || after.lists != before.lists;
    let mut reply = json!({
        "requestId": c.request_id, "replayed": false, "outcome": "applied", "action": c.action,
        "item": after, "before": before.state, "changed": changed, "created": created, "list": list,
        "logged": logged, "candidates": [],
    });
    // "added" | "unchecked" (it was in the cart) | "already" (someone had it waiting): only the first two can be undone.
    if let Some(line) = line {
        reply["line"] = json!(line);
    }
    keep_reply(tx, c.request_id, reply).await
}

/// The list line as it was before an add un-ticked it.
#[derive(Serialize, serde::Deserialize, FromRow)]
struct LineBefore {
    checked: bool,
    checked_at: Option<chrono::DateTime<chrono::Utc>>,
    checked_by: String,
    added_at: chrono::DateTime<chrono::Utc>,
    added_by: String,
    quantity: i32,
}

#[derive(Serialize, serde::Deserialize)]
struct MadeLine {
    entry_id: Uuid,
    item_id: Uuid,
    /// The row's `xmin` right after the add: any later write to the line changes it.
    version: String,
    before: String,
    was: Option<LineBefore>,
}

/// Takes back one add made under request id `of`, and only while its line is exactly as that add left it:
///   outcome "undone":  the line is gone (or ticked again, if the add had un-ticked it) and the pantry mark the add
///                      made is taken back if it is still the item's latest;
///   outcome "changed": someone edited, ticked or asked for the line since: nothing is touched;
///   outcome "gone":    the line is already off the list, or `of` made nothing that can be undone;
///   outcome "expired": more than 10 minutes ago.
/// Once per `request_id` (the same record as `/inventory`).
pub async fn undo_add_request(db: &PgPool, request_id: &str, request: &Value, of: &str) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    if let Some(reply) = claim_request(&mut tx, request_id, request).await? {
        return Ok(reply);
    }
    let reply = |outcome: &str, item: Option<String>| json!({ "requestId": request_id, "replayed": false, "outcome": outcome, "item": item });
    let kept: Option<(Option<String>, bool)> =
        sqlx::query_as(&format!("SELECT undo::text, at > now() - interval '{UNDO_WINDOW}' FROM applied_requests WHERE request_id = $1 FOR UPDATE"))
            .bind(of)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((Some(made), fresh)) = kept else { return keep_reply(tx, request_id, reply("gone", None)).await };
    let Ok(made) = serde_json::from_str::<MadeLine>(&made) else { return keep_reply(tx, request_id, reply("gone", None)).await };
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM items WHERE id = $1").bind(made.item_id).fetch_optional(&mut *tx).await?;
    if !fresh {
        return keep_reply(tx, request_id, reply("expired", name)).await;
    }
    lock_item(&mut tx, made.item_id).await?;
    let now: Option<(String, chrono::DateTime<chrono::Utc>)> =
        sqlx::query_as("SELECT xmin::text, added_at FROM list_entries WHERE id = $1 FOR UPDATE").bind(made.entry_id).fetch_optional(&mut *tx).await?;
    let Some((version, added_at)) = now else { return keep_reply(tx, request_id, reply("gone", name)).await };
    if version != made.version {
        return keep_reply(tx, request_id, reply("changed", name)).await;
    }
    match &made.was {
        None => {
            sqlx::query("DELETE FROM list_entries WHERE id = $1").bind(made.entry_id).execute(&mut *tx).await?;
        }
        Some(w) => {
            sqlx::query("UPDATE list_entries SET checked = $2, checked_at = $3, checked_by = $4, added_at = $5, added_by = $6, quantity = $7 WHERE id = $1")
                .bind(made.entry_id)
                .bind(w.checked)
                .bind(w.checked_at)
                .bind(&w.checked_by)
                .bind(w.added_at)
                .bind(&w.added_by)
                .bind(w.quantity)
                .execute(&mut *tx)
                .await?;
        }
    }
    // The run-out the add logged was written in its transaction, so it carries the line's own time. Take it back only
    // while it is still the latest thing that happened to the item and nobody else is waiting for it.
    let still_listed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM list_entries WHERE item_id = $1 AND NOT checked)").bind(made.item_id).fetch_one(&mut *tx).await?;
    if !still_listed {
        let taken = sqlx::query(&format!("DELETE FROM item_events WHERE kind = 'OUT' AND source = 'assistant' AND at = $2 AND id = {LATEST}"))
            .bind(made.item_id)
            .bind(added_at)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if taken > 0 {
            sqlx::query("UPDATE items SET stock_state = $2, state_changed_at = now() WHERE id = $1")
                .bind(made.item_id)
                .bind(&made.before)
                .execute(&mut *tx)
                .await?;
        }
    }
    keep_reply(tx, request_id, reply("undone", name)).await
}

/// Claims a request id for this transaction. `Some(reply)` = seen before with the
/// same body: the first reply, marked `replayed`, and nothing is to change. The same
/// id with another body is a conflict. A second request with the same id waits here
/// for the first to finish.
pub(crate) async fn claim_request(tx: &mut PgConnection, request_id: &str, request: &Value) -> AppResult<Option<Value>> {
    sqlx::query("DELETE FROM applied_requests WHERE at < now() - interval '30 days'").execute(&mut *tx).await?;
    let claimed = sqlx::query(
        "INSERT INTO applied_requests (request_id, request, reply) VALUES ($1, $2::jsonb, '{}')
         ON CONFLICT (request_id) DO NOTHING",
    )
    .bind(request_id)
    .bind(request.to_string())
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if claimed {
        return Ok(None);
    }
    let (before, reply): (String, String) =
        sqlx::query_as("SELECT request::text, reply::text FROM applied_requests WHERE request_id = $1").bind(request_id).fetch_one(&mut *tx).await?;
    let before: Value = serde_json::from_str(&before).unwrap_or(Value::Null);
    if before != *request {
        return Err(AppError::Conflict("request id was already used for a different change"));
    }
    let mut reply: Value = serde_json::from_str(&reply).unwrap_or_else(|_| json!({}));
    reply["replayed"] = json!(true);
    Ok(Some(reply))
}

/// Most names one remove request may carry.
pub const MAX_REMOVE: usize = 20;

/// For other programs: take named items off one list, once per request id. Per name:
///   exact name (or plural) waiting on this list -> `removed`;
///   exact name not waiting there -> `notOnList`;
///   a near name -> `ask` with the nearest `candidates` (nothing removed for it);
///   nothing like it -> `unknown`.
/// `outcome` is "applied" when anything was removed or nothing needs asking, else "ask".
/// A removal within 10 minutes of the add leaves no trace, as for the phones.
pub async fn remove_from_list(db: &PgPool, request_id: &str, request: &Value, list_id: Uuid, items: &[&str], who: &str) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    if let Some(reply) = claim_request(&mut tx, request_id, request).await? {
        return Ok(reply);
    }
    let list: ListSummary =
        sqlx::query_as("SELECT id, name FROM lists WHERE id = $1").bind(list_id).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound("no such list"))?;
    let (mut removed, mut not_on_list, mut ask, mut unknown) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut seen: Vec<Uuid> = Vec::new();
    for raw in items {
        match match_name(&mut tx, raw).await? {
            Found::Item(id) if seen.contains(&id) => {}
            Found::Item(id) => {
                seen.push(id);
                let name: String = sqlx::query_scalar("SELECT name FROM items WHERE id = $1").bind(id).fetch_one(&mut *tx).await?;
                let mut n = sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND list_id = $2 AND NOT checked")
                    .bind(id)
                    .bind(list.id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                if n == 0 {
                    n = remove_shown_here(&mut tx, id, list.id).await?;
                }
                if n > 0 {
                    after_unlisted(&mut tx, id, who).await?;
                    removed.push(name);
                } else {
                    not_on_list.push(name);
                }
            }
            Found::Ask(near) => ask.push(json!({ "asked": raw, "candidates": near })),
            Found::Unknown => unknown.push(raw.to_string()),
        }
    }
    let outcome = if removed.is_empty() && !ask.is_empty() { "ask" } else { "applied" };
    let reply = json!({
        "requestId": request_id, "replayed": false, "outcome": outcome, "list": list.name,
        "changed": !removed.is_empty(), "removed": removed, "notOnList": not_on_list, "ask": ask, "unknown": unknown,
    });
    keep_reply(tx, request_id, reply).await
}

/// For callers that do slow work (a network call) between claiming and answering: the claim is its own short
/// transaction, committed at once, so no connection or row lock is held meanwhile. The caller must serialise
/// same-id requests itself (the cart holds `send_turn`). `Some(reply)` is the first answer, as `claim_request`.
/// A claim with no reply yet, found while the caller holds that turn, can only be left by a crash or a lost
/// write after the work was done: it is taken over (the work itself skips what it already did).
pub(crate) async fn claim_for_send(db: &PgPool, request_id: &str, request: &Value) -> AppResult<Option<Value>> {
    let mut tx = db.begin().await?;
    match claim_request(&mut tx, request_id, request).await? {
        Some(first) if first.get("requestId").is_some() => {
            tx.commit().await?;
            Ok(Some(first))
        }
        Some(_) => {
            // Same body, no reply kept: take it over.
            sqlx::query("UPDATE applied_requests SET at = now() WHERE request_id = $1").bind(request_id).execute(&mut *tx).await?;
            tx.commit().await?;
            Ok(None)
        }
        None => {
            tx.commit().await?;
            Ok(None)
        }
    }
}

/// Records the reply of a claim made by `claim_for_send`.
pub(crate) async fn finish_request(db: &PgPool, request_id: &str, reply: Value) -> AppResult<()> {
    sqlx::query("UPDATE applied_requests SET reply = $2::jsonb WHERE request_id = $1").bind(request_id).bind(reply.to_string()).execute(db).await?;
    Ok(())
}

/// Forgets a claim whose work failed, so the same id can be tried again. Best effort: a claim left behind is
/// taken over by the next try (see `claim_for_send`).
pub(crate) async fn release_request(db: &PgPool, request_id: &str) {
    let _ = sqlx::query("DELETE FROM applied_requests WHERE request_id = $1 AND reply = '{}'::jsonb").bind(request_id).execute(db).await;
}

pub(crate) async fn keep_reply(mut tx: sqlx::Transaction<'_, sqlx::Postgres>, request_id: &str, reply: Value) -> AppResult<Value> {
    sqlx::query("UPDATE applied_requests SET reply = $2::jsonb WHERE request_id = $1").bind(request_id).bind(reply.to_string()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(reply)
}

// ---------------------------------------------------------------------------
// Recipes and tonight's pick. Which catalog item a line means, and what we can
// make, is worked out in `recipes.rs` from the rows read here.
// ---------------------------------------------------------------------------

/// Every catalog item, for matching recipe lines.
pub async fn catalog(db: &PgPool) -> AppResult<crate::recipes::Catalog> {
    let items: Vec<crate::recipes::CatalogItem> =
        sqlx::query_as("SELECT id, name, name_key, stock_state AS state, usual_list_id FROM items").fetch_all(db).await?;
    Ok(crate::recipes::Catalog::new(items))
}

#[derive(FromRow)]
struct RecipeRow {
    id: Uuid,
    name: String,
    ingredients: Vec<String>,
    steps: Vec<String>,
    serves: String,
    source_url: String,
    minutes: Option<i32>,
    example: bool,
    last_made: Option<chrono::NaiveDate>,
}

const RECIPE: &str = "SELECT r.id, r.name, r.ingredients, r.steps, r.serves, r.source_url, r.minutes, r.example,
        (SELECT max(t.day) FROM tonight t WHERE t.recipe_id = r.id) AS last_made
     FROM recipes r";

fn to_recipe(r: RecipeRow) -> crate::recipes::Recipe {
    crate::recipes::Recipe {
        id: r.id,
        name: r.name,
        ingredients: r.ingredients,
        steps: r.steps,
        serves: r.serves,
        source_url: r.source_url,
        minutes: r.minutes,
        example: r.example,
        last_made: r.last_made,
    }
}

pub async fn recipes(db: &PgPool) -> AppResult<Vec<crate::recipes::Recipe>> {
    let rows: Vec<RecipeRow> = sqlx::query_as(&format!("{RECIPE} ORDER BY lower(r.name)")).fetch_all(db).await?;
    Ok(rows.into_iter().map(to_recipe).collect())
}

pub async fn recipe(db: &PgPool, id: Uuid) -> AppResult<crate::recipes::Recipe> {
    let row: Option<RecipeRow> = sqlx::query_as(&format!("{RECIPE} WHERE r.id = $1")).bind(id).fetch_optional(db).await?;
    row.map(to_recipe).ok_or(AppError::NotFound("no such recipe"))
}

/// What a recipe is made of, as typed or imported.
pub struct RecipeInput<'a> {
    pub name: &'a str,
    pub ingredients: &'a [String],
    pub steps: &'a [String],
    pub serves: &'a str,
    pub source_url: &'a str,
    /// How long it takes, if anyone said. `None` leaves what's there, `Some(None)` clears it.
    pub minutes: Option<Option<i32>>,
}

fn tidy(lines: &[String], most: usize) -> AppResult<Vec<String>> {
    let kept: Vec<String> = lines.iter().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    if kept.len() > crate::recipes::MAX_LINES || kept.iter().any(|l| l.chars().count() > most) {
        return Err(AppError::Invalid("too many lines, or a line too long"));
    }
    Ok(kept)
}

/// New (id None) or replaced. Names are unique, ignoring case.
pub async fn save_recipe(db: &PgPool, id: Option<Uuid>, r: RecipeInput<'_>) -> AppResult<Uuid> {
    let name = r.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 120 {
        return Err(AppError::Invalid("recipe name must be 1-120 characters"));
    }
    let ingredients = tidy(r.ingredients, crate::recipes::MAX_LINE)?;
    let steps = tidy(r.steps, crate::recipes::MAX_STEP)?;
    if r.serves.chars().count() > 40 || r.source_url.chars().count() > 2000 {
        return Err(AppError::Invalid("serves or link too long"));
    }
    if r.minutes.flatten().is_some_and(|m| !(1..=1440).contains(&m)) {
        return Err(AppError::Invalid("minutes must be 1-1440"));
    }
    let taken: Option<Uuid> = sqlx::query_scalar("SELECT id FROM recipes WHERE name_key = $1").bind(names::key(&name)).fetch_optional(db).await?;
    if taken.is_some_and(|t| Some(t) != id) {
        return Err(AppError::Conflict("there is already a recipe by that name"));
    }
    let saved: Option<Uuid> = match id {
        None => Some(
            sqlx::query_scalar(
                "INSERT INTO recipes (name, name_key, ingredients, steps, serves, source_url, minutes) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
            )
            .bind(&name)
            .bind(names::key(&name))
            .bind(&ingredients)
            .bind(&steps)
            .bind(r.serves.trim())
            .bind(r.source_url.trim())
            .bind(r.minutes.flatten())
            .fetch_one(db)
            .await?,
        ),
        Some(id) => {
            sqlx::query_scalar(
                "UPDATE recipes SET name = $2, name_key = $3, ingredients = $4, steps = $5, serves = $6, source_url = $7,
                        minutes = CASE WHEN $8 THEN $9 ELSE minutes END, example = false, updated_at = now()
                 WHERE id = $1 RETURNING id",
            )
            .bind(id)
            .bind(&name)
            .bind(names::key(&name))
            .bind(&ingredients)
            .bind(&steps)
            .bind(r.serves.trim())
            .bind(r.source_url.trim())
            .bind(r.minutes.is_some())
            .bind(r.minutes.flatten())
            .fetch_optional(db)
            .await?
        }
    };
    saved.ok_or(AppError::NotFound("no such recipe"))
}

pub async fn delete_recipe(db: &PgPool, id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM recipes WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

/// The made-up examples, each once (a recipe already by that name is left alone).
pub async fn add_examples(db: &PgPool) -> AppResult<u64> {
    let mut added = 0;
    for (name, serves, ingredients, steps) in crate::recipes::EXAMPLES {
        let lines: Vec<String> = ingredients.iter().map(|s| s.to_string()).collect();
        let how: Vec<String> = steps.iter().map(|s| s.to_string()).collect();
        added += sqlx::query(
            "INSERT INTO recipes (name, name_key, ingredients, steps, serves, example) VALUES ($1, $2, $3, $4, $5, true)
             ON CONFLICT (name_key) DO NOTHING",
        )
        .bind(name)
        .bind(names::key(name))
        .bind(&lines)
        .bind(&how)
        .bind(serves)
        .execute(db)
        .await?
        .rows_affected();
    }
    Ok(added)
}

/// Tonight's pick for a day, if one was made.
pub async fn tonight(db: &PgPool, day: chrono::NaiveDate) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar("SELECT recipe_id FROM tonight WHERE day = $1").bind(day).fetch_optional(db).await?)
}

pub async fn pick_tonight(db: &PgPool, day: chrono::NaiveDate, recipe_id: Uuid, who: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    require(&mut tx, "recipes", recipe_id, "no such recipe").await?;
    sqlx::query(
        "INSERT INTO tonight (day, recipe_id, who) VALUES ($1, $2, $3)
         ON CONFLICT (day) DO UPDATE SET recipe_id = EXCLUDED.recipe_id, who = EXCLUDED.who, at = now()",
    )
    .bind(day)
    .bind(recipe_id)
    .bind(who)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn clear_tonight(db: &PgPool, day: chrono::NaiveDate) -> AppResult<()> {
    sqlx::query("DELETE FROM tonight WHERE day = $1").bind(day).execute(db).await?;
    Ok(())
}

/// "Undo that": the newest line put on any list in the last 10 minutes and not yet
/// ticked comes back off, through the same undo as removing it by hand (the OUT
/// row goes and the item's state goes back). So do the lines put on in the same
/// breath (within a second: "add eggs and milk" is one thing said, so one undo; spoken requests are never that close).
/// Returns each name and list, newest first.
pub async fn undo_last_add(db: &PgPool, who: &str) -> AppResult<Vec<(String, String)>> {
    let last: Vec<(Uuid, String, String)> = sqlx::query_as(
        "WITH newest AS (
           SELECT added_at FROM list_entries WHERE NOT checked AND added_at > now() - interval '10 minutes'
           ORDER BY added_at DESC, id DESC LIMIT 1)
         SELECT e.id, i.name, l.name FROM list_entries e JOIN items i ON i.id = e.item_id JOIN lists l ON l.id = e.list_id, newest
         WHERE NOT e.checked AND e.added_at > now() - interval '10 minutes' AND e.added_at >= newest.added_at - interval '1 second'
         ORDER BY e.added_at DESC, e.id DESC",
    )
    .fetch_all(db)
    .await?;
    let mut done = vec![];
    for (entry, name, list) in last {
        delete_entry(db, entry, who).await?;
        done.push((name, list));
    }
    Ok(done)
}
