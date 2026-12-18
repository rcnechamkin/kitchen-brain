//! Kroger substitutions: when the product an item means is out at the store, which other
//! products to offer, best first. Deterministic: the same inputs always give the same list,
//! no model. It only suggests; nothing here puts anything in the cart or changes a pick.
//!
//! Candidates are what searching the item's words turns up at the store, plus the other
//! products the household has had for the item (`item_products`). Each is ranked by, in order:
//!   1. verified for the household's exclusions before unverified (only with exclusions set);
//!   2. the same kind of thing as the original (shared words) before a similar one;
//!   3. package size: the same, then close (within a third), then different (up to double),
//!      then unknown; more than double or half, or weight against count, is left out;
//!   4. brand, only when the item means one product (the "any brand" default has no
//!      preference): the original's brand, then a brand the household picked before, then
//!      the rest;
//!   5. price today (a sale price counts), then Kroger's own search order.
//!
//! Never offered: the original itself, anything out of stock, and any product that contains
//! (or may contain) what the household excludes (`diet.rs`).

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::diet::{self, Diet, Known, Verdict};
use crate::error::{AppError, AppResult};
use crate::kroger::Product;
use crate::reconcile::{self, Fit, Kind};
use crate::{enrich, kroger, names, products, App};

const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 10;
/// How many search results are candidates.
const TOP: usize = 10;
const OUT: &str = "TEMPORARILY_OUT_OF_STOCK";

/// What the item means, for the brand rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Brand {
    /// Any brand (picked, or the default): no brand preference.
    Any,
    /// One product, so its brand.
    Of(String),
}

pub struct Cand<'a> {
    pub product: &'a Product,
    /// Kroger's search order (0 = best).
    pub rank: usize,
    pub known: Known,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub product: Product,
    /// "same", "close", "different" or "unknown".
    pub size: &'static str,
    /// "same" or "similar" kind of thing as the original.
    pub kind: &'static str,
    /// "clear" (checked against the exclusions) or "unverified" (nothing known inside).
    pub allergens: &'static str,
    pub reasons: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Left {
    pub product_id: String,
    pub description: String,
    pub why: String,
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub suggestions: Vec<Suggestion>,
    pub left_out: Vec<Left>,
}

fn size_word(f: Option<Fit>) -> (&'static str, u8) {
    match f {
        Some(Fit::Same) => ("same", 0),
        Some(Fit::Close) => ("close", 1),
        Some(Fit::Other) => ("different", 2),
        _ => ("unknown", 3),
    }
}

fn price(p: &Product) -> i64 {
    p.promo.or(p.price).unwrap_or(i64::MAX)
}

/// Rank the candidates for an item. `original` is the product the item means (None when it
/// means "any brand" or isn't at the store); `term` its search words; `household` the brands
/// the household has had for it before.
pub fn rank(original: Option<&Product>, term: &str, brand: &Brand, household: &[String], cands: &[Cand], diet: &Diet, limit: usize) -> Outcome {
    // What "the same kind" and "the same size" are measured against.
    let reference_words = match original {
        Some(o) => {
            let brand_words = reconcile::words(&o.brand);
            reconcile::words(&o.description).into_iter().filter(|w| !brand_words.contains(w)).collect::<Vec<_>>()
        }
        None => reconcile::words(term).into_iter().collect(),
    };
    let reference_size =
        original.map(|o| o.size.as_str()).or_else(|| cands.iter().min_by_key(|c| c.rank).map(|c| c.product.size.as_str())).and_then(reconcile::parse_size);

    let mut left_out = Vec::new();
    type Key = (u8, u8, u8, u8, i64, usize, String);
    let mut keep: Vec<(Key, Suggestion)> = Vec::new();
    for c in cands {
        let p = c.product;
        if original.is_some_and(|o| o.product_id == p.product_id) {
            continue;
        }
        let out = |why: String| Left { product_id: p.product_id.clone(), description: p.description.clone(), why };
        if p.stock.as_deref() == Some(OUT) {
            left_out.push(out("out of stock".into()));
            continue;
        }
        let verdict = diet::check(diet, &c.known);
        if let Verdict::Contains { term, why } = &verdict {
            left_out.push(out(format!("{term}: {why}")));
            continue;
        }
        if !diet::offered(diet, &verdict) {
            left_out.push(out("nothing is known about its ingredients".into()));
            continue;
        }
        let fit = match (reference_size, reconcile::parse_size(&p.size)) {
            (Some(a), Some(b)) => Some(reconcile::fit(a, b)),
            _ => None,
        };
        if fit == Some(Fit::Incompatible) {
            left_out.push(out(format!("package size ({}) is too different", p.size)));
            continue;
        }
        let (size, size_rank) = size_word(fit);
        let words = reconcile::words(&p.description);
        let same_kind = !reference_words.is_empty() && reference_words.iter().filter(|w| words.contains(*w)).count() * 10 >= reference_words.len() * 6;
        let (brand_rank, brand_reason) = match brand {
            Brand::Any => (0, None),
            Brand::Of(b) if reconcile::agree(Kind::Brand, b, &p.brand) => (0, Some("same brand")),
            Brand::Of(_) if household.iter().any(|h| reconcile::agree(Kind::Brand, h, &p.brand)) => (1, Some("a brand you've had before")),
            Brand::Of(_) => (2, None),
        };
        let unverified = verdict == Verdict::Unverified;
        let mut reasons = vec![format!("{} kind", if same_kind { "same" } else { "similar" }), format!("{size} size")];
        reasons.extend(brand_reason.map(str::to_string));
        if p.promo.is_some() {
            reasons.push("on sale".into());
        }
        if unverified {
            reasons.push("ingredients unknown".into());
        }
        let key = (u8::from(unverified), u8::from(!same_kind), size_rank, brand_rank, price(p), c.rank, p.product_id.clone());
        keep.push((
            key,
            Suggestion {
                product: p.clone(),
                size,
                kind: if same_kind { "same" } else { "similar" },
                allergens: if unverified { "unverified" } else { "clear" },
                reasons,
            },
        ));
    }
    keep.sort_by(|a, b| a.0.cmp(&b.0));
    Outcome { suggestions: keep.into_iter().map(|(_, s)| s).take(limit).collect(), left_out }
}

// ---------------------------------------------------------------------------
// The route.
// ---------------------------------------------------------------------------

pub(crate) fn routes() -> Router<App> {
    Router::new().route("/api/v1/kroger/substitutes/{item}", get(substitutes))
}

#[derive(Deserialize)]
struct Q {
    limit: Option<usize>,
}

/// Substitutes for an item at the household's Kroger store. `needed` says whether the product
/// the item means is out (or not at the store today); the list is there either way. Reads
/// Kroger like the picker does (cached, at most one search and one batched price call).
async fn substitutes(State(app): State<App>, Path(item): Path<Uuid>, Query(q): Query<Q>) -> AppResult<Json<Value>> {
    let k = app.kroger.as_deref().ok_or(AppError::NotFound("kroger is not set up"))?;
    let name: String =
        sqlx::query_scalar("SELECT name FROM items WHERE id = $1").bind(item).fetch_optional(&app.db).await?.ok_or(AppError::NotFound("no such item"))?;
    let location: String = sqlx::query_scalar::<_, Option<String>>("SELECT location_id FROM kroger_store")
        .fetch_optional(&app.db)
        .await?
        .flatten()
        .ok_or(AppError::Invalid("pick the Kroger store first"))?;
    let choice: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT product_id, any_term FROM kroger_choices WHERE item_id = $1").bind(item).fetch_optional(&app.db).await?;
    let (picked, term) = match choice {
        Some((Some(id), _)) => (Some(id), names::key(&name)),
        Some((None, Some(t))) => (None, t),
        _ => (None, names::key(&name)),
    };
    if term.chars().count() < 3 {
        return Err(AppError::Invalid("the item's name is too short to search"));
    }
    let mut budget = 1;
    let found: Vec<String> = kroger::search_ids(k, &app.db, &location, &term, &mut budget).await?.unwrap_or_default().into_iter().take(TOP).collect();
    // Other products the household has had for this item.
    let linked: Vec<String> = sqlx::query_scalar(
        "SELECT pi.raw_id FROM item_products ip JOIN product_ids pi ON pi.gtin14 = ip.gtin14 AND pi.source = 'kroger_product_id'
          WHERE ip.item_id = $1 ORDER BY ip.linked_at DESC, pi.raw_id",
    )
    .bind(item)
    .fetch_all(&app.db)
    .await?;
    let mut want: Vec<String> = Vec::new();
    for id in picked.iter().chain(found.iter()).chain(linked.iter()) {
        if !want.contains(id) {
            want.push(id.clone());
        }
    }
    let all = kroger::products_for(k, &app.db, &location, &want).await?;
    let original = picked.as_ref().and_then(|id| all.get(id));
    let needed = match (&picked, original) {
        (Some(_), None) => true,
        (Some(_), Some(o)) => o.stock.as_deref() == Some(OUT),
        _ => false,
    };
    let brand = original.map_or(Brand::Any, |o| Brand::Of(o.brand.clone()));
    let household: Vec<String> = linked.iter().filter_map(|id| all.get(id)).map(|p| p.brand.clone()).filter(|b| !b.is_empty()).collect();
    let diet = diet::load(&app.db).await?;
    let mut cands = Vec::new();
    for (rank, id) in want.iter().enumerate() {
        let Some(p) = all.get(id) else { continue };
        let rows = match products::kroger_upc13(&p.upc) {
            Ok(g) => enrich::rows(&app.db, &g).await?,
            Err(_) => Vec::new(),
        };
        let known = Known::from_rows(&rows, &[&p.description, &p.brand]);
        cands.push(Cand { product: p, rank, known });
    }
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let out = rank(original, &term, &brand, &household, &cands, &diet, limit);
    Ok(Json(json!({
        "item": { "id": item, "name": name },
        "original": original,
        "needed": needed,
        "anyBrand": brand == Brand::Any,
        "diet": { "exclude": diet.exclude, "allowUnverified": diet.allow_unverified },
        "suggestions": out.suggestions,
        "leftOut": out.left_out.into_iter().take(20).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prod(id: &str, brand: &str, desc: &str, size: &str, cents: i64) -> Product {
        Product {
            product_id: id.into(),
            upc: id.into(),
            brand: brand.into(),
            description: desc.into(),
            size: size.into(),
            price: Some(cents),
            ..Product::default()
        }
    }

    fn cand<'a>(p: &'a Product, rank: usize, known: Known) -> Cand<'a> {
        Cand { product: p, rank, known }
    }

    fn ids(o: &Outcome) -> Vec<&str> {
        o.suggestions.iter().map(|s| s.product.product_id.as_str()).collect()
    }

    fn none() -> Diet {
        Diet::default()
    }

    #[test]
    fn size_first_then_brand_then_price_for_a_picked_product() {
        let orig = prod("o", "Silk", "Silk Oat Milk", "64 fl oz", 499);
        let same_brand_far = prod("a", "Silk", "Silk Oat Milk Barista", "32 fl oz", 299);
        let same_size_other = prod("b", "Oatly", "Oatly Oat Milk", "64 fl oz", 599);
        let same_size_cheap = prod("c", "Kroger", "Kroger Oat Milk", "1.89 L", 349);
        let close = prod("d", "Silk", "Silk Oat Milk", "52 fl oz", 399);
        let c = [
            cand(&same_brand_far, 0, Known::default()),
            cand(&same_size_other, 1, Known::default()),
            cand(&same_size_cheap, 2, Known::default()),
            cand(&close, 3, Known::default()),
        ];
        let out = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &[], &c, &none(), 5);
        // Same size first: the cheaper Kroger one and the dearer Oatly one both before any other
        // size; brand matters before price, and neither is Silk, so price decides between them.
        // Then the close size (Silk), then the different one (Silk, half the size).
        assert_eq!(ids(&out), vec!["c", "b", "d", "a"]);
        assert_eq!(out.suggestions[0].size, "same");
        assert_eq!(out.suggestions[2].size, "close");
        assert_eq!(out.suggestions[3].size, "different");
    }

    #[test]
    fn a_matching_brand_beats_a_cheaper_one_in_the_same_size() {
        let orig = prod("o", "Silk", "Silk Oat Milk", "64 fl oz", 499);
        let silk = prod("s", "Silk", "Silk Oat Milk Unsweetened", "64 fl oz", 549);
        let cheap = prod("k", "Kroger", "Kroger Oat Milk", "64 fl oz", 299);
        let had = prod("h", "Oatly", "Oatly Oat Milk", "64 fl oz", 499);
        let c = [cand(&cheap, 0, Known::default()), cand(&had, 1, Known::default()), cand(&silk, 2, Known::default())];
        let out = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &["Oatly".into()], &c, &none(), 5);
        assert_eq!(ids(&out), vec!["s", "h", "k"]);
        assert!(out.suggestions[0].reasons.contains(&"same brand".to_string()));
        assert!(out.suggestions[1].reasons.contains(&"a brand you've had before".to_string()));
    }

    #[test]
    fn any_brand_has_no_brand_preference_so_price_decides() {
        let a = prod("a", "Silk", "Silk Oat Milk", "64 fl oz", 499);
        let b = prod("b", "Kroger", "Kroger Oat Milk", "64 fl oz", 299);
        let mut sale = prod("c", "Oatly", "Oatly Oat Milk", "64 fl oz", 599);
        sale.promo = Some(250);
        let c = [cand(&a, 0, Known::default()), cand(&b, 1, Known::default()), cand(&sale, 2, Known::default())];
        let out = rank(None, "oat milk", &Brand::Any, &[], &c, &none(), 5);
        assert_eq!(ids(&out), vec!["c", "b", "a"]);
        assert!(out.suggestions[0].reasons.contains(&"on sale".to_string()));
    }

    #[test]
    fn the_same_kind_of_thing_comes_before_a_merely_similar_one() {
        let orig = prod("o", "Barilla", "Barilla Spaghetti", "16 oz", 199);
        let penne = prod("p", "Barilla", "Barilla Penne Rigate", "16 oz", 99);
        let spag = prod("s", "Kroger", "Kroger Spaghetti Pasta", "16 oz", 149);
        let c = [cand(&penne, 0, Known::default()), cand(&spag, 1, Known::default())];
        let out = rank(Some(&orig), "spaghetti", &Brand::Of("Barilla".into()), &[], &c, &none(), 5);
        assert_eq!(ids(&out), vec!["s", "p"]);
        assert_eq!((out.suggestions[0].kind, out.suggestions[1].kind), ("same", "similar"));
    }

    #[test]
    fn the_original_and_out_of_stock_and_wrong_sized_products_are_never_offered() {
        let orig = prod("o", "Swanson", "Swanson Chicken Broth", "32 oz", 249);
        let mut out_of_stock = prod("x", "Kroger", "Kroger Chicken Broth", "32 oz", 199);
        out_of_stock.stock = Some(OUT.into());
        let small = prod("s", "Kroger", "Kroger Chicken Broth", "14.5 oz", 99);
        let bulk = prod("u", "Kroger", "Kroger Chicken Broth", "12 ct", 999);
        let ok = prod("k", "Kroger", "Kroger Chicken Broth", "32 oz", 229);
        let c = [
            cand(&orig, 0, Known::default()),
            cand(&out_of_stock, 1, Known::default()),
            cand(&small, 2, Known::default()),
            cand(&bulk, 3, Known::default()),
            cand(&ok, 4, Known::default()),
        ];
        let out = rank(Some(&orig), "chicken broth", &Brand::Of("Swanson".into()), &[], &c, &none(), 5);
        assert_eq!(ids(&out), vec!["k"]);
        let why: Vec<(&str, &str)> = out.left_out.iter().map(|l| (l.product_id.as_str(), l.why.as_str())).collect();
        assert_eq!(why[0], ("x", "out of stock"));
        assert!(why[1].1.starts_with("package size"));
        assert_eq!(why.len(), 3);
    }

    #[test]
    fn excluded_allergens_are_never_suggested_however_well_they_rank() {
        let orig = prod("o", "Silk", "Silk Oat Milk", "64 fl oz", 499);
        let best = prod("a", "Silk", "Silk Oat Milk Original", "64 fl oz", 399);
        let ok = prod("b", "Kroger", "Kroger Oat Milk", "64 fl oz", 449);
        let tagged = Known { allergens: Some(["gluten".to_string(), "soybeans".to_string()].into_iter().collect()), ..Known::default() };
        let clean = Known { allergens: Some(Default::default()), ingredients: vec!["Oat base (water, oats), sea salt".into()], ..Known::default() };
        let c = [cand(&best, 0, tagged), cand(&ok, 1, clean)];
        let d = Diet { exclude: vec!["soy".into()], allow_unverified: false };
        let out = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &[], &c, &d, 5);
        assert_eq!(ids(&out), vec!["b"]);
        assert_eq!(out.left_out[0].product_id, "a");
        assert!(out.left_out[0].why.contains("soybeans"), "{}", out.left_out[0].why);
        assert_eq!(out.suggestions[0].allergens, "clear");
    }

    #[test]
    fn unknown_ingredients_are_left_out_unless_the_household_allows_them_and_then_come_last() {
        let orig = prod("o", "Silk", "Silk Oat Milk", "64 fl oz", 499);
        let unknown = prod("u", "Silk", "Silk Oat Milk Original", "64 fl oz", 299);
        let known = prod("k", "Kroger", "Kroger Oat Milk", "64 fl oz", 599);
        let clean = Known { allergens: Some(Default::default()), ingredients: vec!["oats, water".into()], ..Known::default() };
        let c = [cand(&unknown, 0, Known::default()), cand(&known, 1, clean)];
        let mut d = Diet { exclude: vec!["peanut".into()], allow_unverified: false };
        let strict = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &[], &c, &d, 5);
        assert_eq!(ids(&strict), vec!["k"]);
        assert_eq!(strict.left_out[0].why, "nothing is known about its ingredients");
        d.allow_unverified = true;
        let lax = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &[], &c, &d, 5);
        assert_eq!(ids(&lax), vec!["k", "u"], "verified first, even though the unknown one is cheaper and the original's brand");
        assert_eq!(lax.suggestions[1].allergens, "unverified");
        // No exclusions: nothing is held back for lack of knowledge.
        let free = rank(Some(&orig), "oat milk", &Brand::Of("Silk".into()), &[], &c, &none(), 5);
        assert_eq!(ids(&free), vec!["u", "k"]);
    }

    #[test]
    fn the_same_inputs_in_any_order_give_the_same_list_and_the_limit_holds() {
        let a = prod("a", "A", "Plain Rice", "2 lb", 300);
        let b = prod("b", "B", "Plain Rice", "2 lb", 300);
        let c = prod("c", "C", "Plain Rice", "2 lb", 300);
        let fwd = [cand(&a, 0, Known::default()), cand(&b, 0, Known::default()), cand(&c, 0, Known::default())];
        let rev = [cand(&c, 0, Known::default()), cand(&b, 0, Known::default()), cand(&a, 0, Known::default())];
        let x = rank(None, "rice", &Brand::Any, &[], &fwd, &none(), 2);
        let y = rank(None, "rice", &Brand::Any, &[], &rev, &none(), 2);
        assert_eq!(ids(&x), vec!["a", "b"]);
        assert_eq!(ids(&x), ids(&y));
    }
}
