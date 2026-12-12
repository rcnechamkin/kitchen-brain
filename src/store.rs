//! All database access. The rules of the inventory live here:
//!   * putting an item on a list means we are OUT of it
//!   * checking it off in the store means it is STOCKED
//!   * saying we have it takes it off the lists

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

async fn set_state(tx: &mut PgConnection, item_id: Uuid, state: Stock, bought: bool) -> AppResult<()> {
    sqlx::query(
        "UPDATE items SET stock_state = $2, state_changed_at = now(),
                last_bought_at = CASE WHEN $3 THEN now() ELSE last_bought_at END
         WHERE id = $1",
    )
    .bind(item_id)
    .bind(state.as_str())
    .bind(bought)
    .execute(tx)
    .await?;
    Ok(())
}

/// Put an item on a list (un-checking it if it was in the cart) and mark it OUT.
async fn put_on_list(tx: &mut PgConnection, list_id: Uuid, item_id: Uuid) -> AppResult<(&'static str, Uuid)> {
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
    set_state(tx, item_id, Stock::Out, false).await?;
    Ok(outcome)
}

/// "I'm out of X": find X in the catalog (or create it under Other) and list it.
pub async fn add(db: &PgPool, list: &ListSummary, raw: &str) -> AppResult<Added> {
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
    let (result, entry_id) = put_on_list(&mut tx, list.id, item_id).await?;
    let item: Entry = sqlx::query_as(&format!("{ENTRY} WHERE e.id = $1")).bind(entry_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Added { result, list: list.name.clone(), item, known })
}

/// In the cart means it is coming home; taking it back out means we still need it.
pub async fn set_checked(db: &PgPool, entry_id: Uuid, checked: bool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let item_id: Uuid = sqlx::query_scalar(
        "UPDATE list_entries SET checked = $2, checked_at = CASE WHEN $2 THEN now() END
         WHERE id = $1 RETURNING item_id",
    )
    .bind(entry_id)
    .bind(checked)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("no such entry"))?;
    let state = if checked { Stock::Stocked } else { Stock::Out };
    set_state(&mut tx, item_id, state, checked).await?;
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
            put_on_list(&mut tx, default_list.id, item_id).await?;
        }
        Stock::Stocked => {
            sqlx::query("DELETE FROM list_entries WHERE item_id = $1 AND NOT checked")
                .bind(item_id)
                .execute(&mut *tx)
                .await?;
            set_state(&mut tx, item_id, Stock::Stocked, false).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
