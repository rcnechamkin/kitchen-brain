//! What the purchase history says about each item's rhythm, in the household's terms: "usually
//! every ~14 days", how sure that is, and whether it is about time. Built on `store::stats` (so on
//! the same `item_events` the "Due" logic reads, receipts included) and never on a quantity
//! nobody measured: nothing here says how much is left, only how long it has been.
//!
//! Two things come out of it:
//!   * `GET /api/v1/replenish`: items with a rhythm, why we think so and whether they are due;
//!   * `shaky`: the STOCKED items whose rhythm says they should be gone by now, which Tonight
//!     uses (only) to break ties between recipes that are level on everything else.

use std::collections::HashSet;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppResult;
use crate::store::{self, ItemStats};
use crate::App;

/// Fewest purchases before a rhythm is claimed at all (the stats' own rule: three).
pub const MIN_BOUGHT: i64 = 3;
/// A Have is "shaky" once this many usual gaps have passed since it was last bought or checked.
pub const SHAKY_AFTER_GAPS: f64 = 1.5;
/// ...and only for a rhythm that is solid: at least this many purchases, gaps within the usual one.
pub const SHAKY_MIN_BOUGHT: i64 = 4;
pub const SHAKY_MAX_SPREAD: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Many purchases at hardly varying gaps.
    High,
    /// A handful of purchases, gaps fairly even.
    Medium,
    /// Three or so purchases, or gaps that vary: a guess.
    Low,
}

/// Where an item is in its rhythm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// The existing "Due" rule says so (steady rhythm and it is about time, or the run-out cycle).
    Due,
    /// Close to the usual gap, not yet there.
    Soon,
    /// Plenty of time left by the rhythm.
    Later,
    /// Far past any usual gap: probably not something we buy any more.
    Quiet,
}

/// One item's rhythm. `every_days` is the usual (median) gap between recent purchases.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Habit {
    pub item_id: Uuid,
    pub name: String,
    pub state: String,
    pub every_days: i64,
    pub purchases: i64,
    pub confidence: Confidence,
    pub phase: Phase,
    pub days_since: Option<i64>,
    /// "Usually every ~14 days (fairly sure)": the one sentence the phone shows.
    pub say: String,
    /// In the Pantry's words: worth putting on a list. True only for Due items that are neither
    /// Out nor Low (those are on a list already).
    pub suggest: bool,
}

/// How sure the rhythm is, from how many purchases it rests on and how much the gaps vary.
pub fn confidence(bought: i64, spread: Option<f64>) -> Confidence {
    match spread {
        Some(s) if bought >= 6 && s <= 0.35 => Confidence::High,
        Some(s) if bought >= 4 && s <= 0.75 => Confidence::Medium,
        _ => Confidence::Low,
    }
}

/// The days since the item was bought or someone said we have it, against its usual gap.
pub fn phase(due: bool, days_since: Option<f64>, every: f64) -> Phase {
    let ratio = days_since.map(|d| d / every);
    match ratio {
        _ if due => Phase::Due,
        Some(r) if r > 3.0 => Phase::Quiet,
        Some(r) if r >= 0.7 => Phase::Soon,
        _ => Phase::Later,
    }
}

fn sentence(every: i64, c: Confidence) -> String {
    let sure = match c {
        Confidence::High => "",
        Confidence::Medium => " (fairly sure)",
        Confidence::Low => " (a guess)",
    };
    format!("Usually every ~{every} days{sure}")
}

/// An item's rhythm, or None until three purchases give it one.
pub fn habit(s: &ItemStats) -> Option<Habit> {
    let every = s.usual_gap.filter(|g| *g > 0.0)?;
    if s.bought < MIN_BOUGHT {
        return None;
    }
    let c = confidence(s.bought, s.gap_spread);
    let every_days = (every.round() as i64).max(1);
    let p = phase(s.due, s.days_since_bought, every);
    Some(Habit {
        item_id: s.id,
        name: s.name.clone(),
        state: s.state.clone(),
        every_days,
        purchases: s.bought,
        confidence: c,
        phase: p,
        days_since: s.days_since_bought.map(|d| d.floor() as i64),
        say: sentence(every_days, c),
        suggest: s.due && !matches!(s.state.as_str(), "OUT" | "LOW"),
    })
}

/// STOCKED items whose rhythm is solid and says they should be gone by now: a Have we have
/// least reason to be sure of. UNKNOWN is already a "check"; OUT and LOW are not Have.
pub fn shaky(stats: &[ItemStats]) -> HashSet<Uuid> {
    stats
        .iter()
        .filter(|s| s.state == "STOCKED" && s.bought >= SHAKY_MIN_BOUGHT)
        .filter(|s| s.gap_spread.is_some_and(|g| g <= SHAKY_MAX_SPREAD))
        .filter(|s| match (s.usual_gap, s.days_since_bought) {
            (Some(gap), Some(days)) => gap > 0.0 && days >= SHAKY_AFTER_GAPS * gap,
            _ => false,
        })
        .map(|s| s.id)
        .collect()
}

pub(crate) fn routes() -> Router<App> {
    Router::new().route("/api/v1/replenish", get(replenish))
}

#[derive(Deserialize)]
struct ReplenishQuery {
    /// Only what is worth suggesting now.
    #[serde(default)]
    suggest: bool,
}

/// Items with a rhythm, due ones first. Read-only; the app decides what to do with them.
async fn replenish(State(app): State<App>, Query(q): Query<ReplenishQuery>) -> AppResult<Json<Value>> {
    let stats = store::stats(&app.db).await?;
    let mut habits: Vec<Habit> = stats.iter().filter_map(habit).filter(|h| !q.suggest || h.suggest).collect();
    let order = |p: Phase| match p {
        Phase::Due => 0,
        Phase::Soon => 1,
        Phase::Later => 2,
        Phase::Quiet => 3,
    };
    habits.sort_by(|a, b| order(a.phase).cmp(&order(b.phase)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(Json(json!({ "habits": habits })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn stats(name: &str, state: &str, bought: i64, gap: Option<f64>, spread: Option<f64>, since: Option<f64>, due: bool) -> ItemStats {
        ItemStats {
            id: Uuid::new_v4(),
            name: name.into(),
            aisle: "Other".into(),
            state: state.into(),
            bought,
            ran_out: 0,
            last_bought: Some(Utc::now()),
            last_out: None,
            days_between_buys: gap,
            days_it_lasts: None,
            days_without: None,
            runs_out_every: None,
            usual_gap: gap,
            days_since_bought: since,
            gap_spread: spread,
            recent: vec![],
            usual_quantity: 1,
            due,
        }
    }

    #[test]
    fn no_rhythm_until_three_purchases() {
        assert!(habit(&stats("Eggs", "STOCKED", 2, Some(7.0), Some(0.1), Some(3.0), false)).is_none());
        assert!(habit(&stats("Eggs", "STOCKED", 3, None, None, Some(3.0), false)).is_none());
        assert!(habit(&stats("Eggs", "STOCKED", 3, Some(7.0), Some(0.1), Some(3.0), false)).is_some());
    }

    #[test]
    fn confidence_grows_with_purchases_and_steadiness() {
        assert_eq!(confidence(3, Some(0.1)), Confidence::Low);
        assert_eq!(confidence(5, Some(0.5)), Confidence::Medium);
        assert_eq!(confidence(8, Some(0.2)), Confidence::High);
        assert_eq!(confidence(8, Some(1.4)), Confidence::Low);
        assert_eq!(confidence(8, None), Confidence::Low);
    }

    #[test]
    fn the_sentence_says_days_and_how_sure_never_an_amount() {
        let h = habit(&stats("Oat milk", "STOCKED", 5, Some(13.6), Some(0.4), Some(6.0), false)).unwrap();
        assert_eq!(h.every_days, 14);
        assert_eq!(h.say, "Usually every ~14 days (fairly sure)");
        assert_eq!(h.phase, Phase::Later);
        assert!(!h.suggest);
    }

    #[test]
    fn phases_follow_the_usual_gap_and_due_comes_from_the_existing_rule() {
        assert_eq!(phase(true, Some(14.0), 14.0), Phase::Due);
        assert_eq!(phase(false, Some(10.0), 14.0), Phase::Soon);
        assert_eq!(phase(false, Some(3.0), 14.0), Phase::Later);
        assert_eq!(phase(false, Some(60.0), 14.0), Phase::Quiet);
        let due = habit(&stats("Coffee", "STOCKED", 6, Some(14.0), Some(0.2), Some(15.0), true)).unwrap();
        assert!(due.suggest);
        let listed = habit(&stats("Coffee", "OUT", 6, Some(14.0), Some(0.2), Some(15.0), true)).unwrap();
        assert!(!listed.suggest, "already on a list");
    }

    #[test]
    fn shaky_needs_a_solid_rhythm_and_a_stocked_item_long_past_its_gap() {
        let old = stats("Rice", "STOCKED", 6, Some(14.0), Some(0.3), Some(60.0), false);
        let fresh = stats("Pasta", "STOCKED", 6, Some(14.0), Some(0.3), Some(1.0), false);
        let few = stats("Lentils", "STOCKED", 3, Some(14.0), Some(0.3), Some(60.0), false);
        let wild = stats("Chips", "STOCKED", 6, Some(14.0), Some(2.0), Some(60.0), false);
        let out = stats("Salt", "OUT", 6, Some(14.0), Some(0.3), Some(60.0), false);
        let near = stats("Beans", "STOCKED", 6, Some(14.0), Some(0.3), Some(20.0), false);
        let old_id = old.id;
        let set = shaky(&[old, fresh, few, wild, out, near]);
        assert_eq!(set, HashSet::from([old_id]));
    }
}
