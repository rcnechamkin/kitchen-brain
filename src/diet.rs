//! The household's dietary exclusions (`diet_exclusions`, default none) and the check a
//! product has to pass before Kroger substitution suggestions offer it. Deterministic text and
//! tag matching, no model.
//!
//! A term is what a person typed ("peanut", "dairy", "cilantro"). Known allergen words map to
//! Open Food Facts' allergen keys (`milk`, `eggs`, `peanuts`, `nuts`, `soybeans`, `gluten`,
//! `fish`, `crustaceans`, `molluscs`, `sesame-seeds`, `mustard`, `celery`, `lupin`,
//! `sulphur-dioxide-and-sulphites`): a product whose allergen or "may contain" tags include
//! the key is out, and so is one whose ingredients or name use a word that means it
//! ("whey", "casein", "butter" for milk). Any other term is matched as a word in the
//! ingredients and the name. Erring toward leaving a product out: "coconut milk" has milk in
//! its name, so an almond exclusion drops it; plant milks ("oat milk") are not dairy.
//!
//! A product whose allergens and ingredients are both unknown can't be checked. With
//! exclusions set, that product is only offered when `allow_unverified` is on (default off),
//! and then flagged.

use std::collections::BTreeSet;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::enrich::{Facts, Row};
use crate::error::{AppError, AppResult};
use crate::App;

/// Most terms the household can list.
pub const MAX_TERMS: usize = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diet {
    pub exclude: Vec<String>,
    pub allow_unverified: bool,
}

/// An allergen key and the words that mean it in an ingredient list or a name.
const ALLERGENS: [(&str, &[&str], &[&str]); 14] = [
    (
        "milk",
        &["milk", "dairy", "lactose"],
        &[
            "milk",
            "buttermilk",
            "whey",
            "casein",
            "caseinate",
            "lactose",
            "butter",
            "cream",
            "cheese",
            "yogurt",
            "yoghurt",
            "ghee",
            "curd",
            "curds",
            "lactoglobulin",
        ],
    ),
    ("eggs", &["egg", "eggs"], &["egg", "eggs", "albumin", "mayonnaise"]),
    ("peanuts", &["peanut", "peanuts"], &["peanut", "peanuts", "groundnut"]),
    (
        "nuts",
        &["nut", "nuts", "tree nut", "tree nuts"],
        &[
            "almond",
            "almonds",
            "walnut",
            "walnuts",
            "cashew",
            "cashews",
            "pecan",
            "pecans",
            "hazelnut",
            "hazelnuts",
            "pistachio",
            "pistachios",
            "macadamia",
            "praline",
            "marzipan",
            "gianduja",
            "brazil nut",
            "tree nut",
            "tree nuts",
            "nuts",
        ],
    ),
    ("soybeans", &["soy", "soya", "soybean", "soybeans"], &["soy", "soya", "soybean", "soybeans", "edamame", "tofu", "tempeh", "miso"]),
    ("gluten", &["gluten", "wheat"], &["wheat", "gluten", "barley", "rye", "spelt", "malt", "semolina", "farina", "flour"]),
    ("fish", &["fish"], &["fish", "anchovy", "anchovies", "salmon", "tuna", "cod", "tilapia", "sardine", "sardines"]),
    (
        "crustaceans",
        &["crustacean", "crustaceans", "shellfish", "shrimp", "crab", "lobster"],
        &["shrimp", "prawn", "prawns", "crab", "lobster", "crawfish", "crayfish", "krill"],
    ),
    (
        "molluscs",
        &["mollusc", "molluscs", "mollusk", "mollusks", "shellfish"],
        &["clam", "clams", "oyster", "oysters", "mussel", "mussels", "squid", "scallop", "scallops", "snail"],
    ),
    ("sesame-seeds", &["sesame"], &["sesame", "tahini"]),
    ("mustard", &["mustard"], &["mustard"]),
    ("celery", &["celery"], &["celery", "celeriac"]),
    ("lupin", &["lupin", "lupine"], &["lupin", "lupine"]),
    (
        "sulphur-dioxide-and-sulphites",
        &["sulfite", "sulfites", "sulphite", "sulphites"],
        &["sulfite", "sulfites", "sulphite", "sulphites", "sulphur dioxide", "sulfur dioxide"],
    ),
];

/// Lower-case, single-spaced, control characters out: how terms are stored.
pub fn clean_term(raw: &str) -> Option<String> {
    let t: String = raw.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    ((2..=40).contains(&t.chars().count()) && !t.chars().any(char::is_control)).then_some(t)
}

/// The allergen keys a term stands for (shellfish is both crustaceans and molluscs).
fn keys_for(term: &str) -> Vec<&'static str> {
    ALLERGENS.iter().filter(|(_, names, _)| names.contains(&term)).map(|(key, _, _)| *key).collect()
}

/// Words that make "milk" a plant drink, not dairy ("oat milk", "coconut milk").
const PLANT: [&str; 11] = ["oat", "almond", "coconut", "soy", "soya", "rice", "cashew", "hemp", "pea", "flax", "macadamia"];

/// Whether `word` (one or more words) is in `text` as a whole word, with a plural "s" or
/// "es" allowed ("almonds" is "almond").
fn has_word(text: &str, word: &str) -> bool {
    let text = text.to_lowercase();
    let mut from = 0;
    while let Some(at) = text[from..].find(word) {
        let start = from + at;
        let end = start + word.len();
        let before_ok = text[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let rest = &text[end..];
        let tail = rest.strip_prefix("es").or_else(|| rest.strip_prefix('s')).unwrap_or(rest);
        let after_ok = rest.chars().next().is_none_or(|c| !c.is_alphanumeric()) || tail.chars().next().is_none_or(|c| !c.is_alphanumeric());
        let plant_milk = word == "milk" && text[..start].trim_end().rsplit(|c: char| !c.is_alphanumeric()).next().is_some_and(|prev| PLANT.contains(&prev));
        if before_ok && after_ok && !plant_milk {
            return true;
        }
        from = start + word.len().max(1);
        if from >= text.len() {
            break;
        }
    }
    false
}

/// What is known about a product, merged across sources.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    /// None = no source said (not "none").
    pub allergens: Option<BTreeSet<String>>,
    pub traces: BTreeSet<String>,
    pub ingredients: Vec<String>,
    /// The product's names and brands (Kroger's description, a source's name).
    pub names: Vec<String>,
}

impl Known {
    /// From the cached source rows plus the names the store gave it.
    pub fn from_rows(rows: &[Row], names: &[&str]) -> Known {
        let mut k = Known { names: names.iter().filter(|n| !n.trim().is_empty()).map(|n| n.to_string()).collect(), ..Known::default() };
        for r in rows.iter().filter(|r| r.status == "found") {
            k.add(&r.facts);
        }
        k
    }

    fn add(&mut self, f: &Facts) {
        if let Some(a) = &f.allergens {
            self.allergens.get_or_insert_with(BTreeSet::new).extend(a.iter().cloned());
        }
        if let Some(t) = &f.traces {
            self.traces.extend(t.iter().cloned());
        }
        if let Some(i) = &f.ingredients {
            self.ingredients.push(i.clone());
        }
        if let Some(n) = &f.name {
            self.names.push(n.clone());
        }
    }

    /// Whether anything about what's inside is known.
    pub fn checked(&self) -> bool {
        self.allergens.is_some() || !self.ingredients.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing the household excludes was found, and there was something to check.
    Clear,
    /// Contains (or may contain) an excluded thing: the term, and why.
    Contains { term: String, why: String },
    /// Exclusions are set but nothing is known about what's inside.
    Unverified,
}

/// Check a product against the household's exclusions.
pub fn check(diet: &Diet, known: &Known) -> Verdict {
    for term in &diet.exclude {
        let keys = keys_for(term);
        for key in &keys {
            if known.allergens.as_ref().is_some_and(|a| a.contains(*key)) {
                return Verdict::Contains { term: term.clone(), why: format!("its allergens list {key}") };
            }
            if known.traces.contains(*key) {
                return Verdict::Contains { term: term.clone(), why: format!("it may contain {key}") };
            }
        }
        let words: Vec<&str> = if keys.is_empty() {
            vec![term.as_str()]
        } else {
            ALLERGENS.iter().filter(|(k, _, _)| keys.contains(k)).flat_map(|(_, _, w)| w.iter().copied()).collect()
        };
        let texts = known.ingredients.iter().map(|t| ("its ingredients", t)).chain(known.names.iter().map(|t| ("its name", t)));
        for (place, text) in texts {
            if let Some(w) = words.iter().find(|w| has_word(text, w)) {
                return Verdict::Contains { term: term.clone(), why: format!("{w} is in {place}") };
            }
        }
    }
    if !diet.exclude.is_empty() && !known.checked() {
        Verdict::Unverified
    } else {
        Verdict::Clear
    }
}

/// Whether a verdict lets a product be offered.
pub fn offered(diet: &Diet, v: &Verdict) -> bool {
    match v {
        Verdict::Clear => true,
        Verdict::Unverified => diet.allow_unverified,
        Verdict::Contains { .. } => false,
    }
}

pub async fn load(db: &PgPool) -> sqlx::Result<Diet> {
    let exclude: Vec<String> = sqlx::query_scalar("SELECT term FROM diet_exclusions ORDER BY term").fetch_all(db).await?;
    let allow_unverified: bool = sqlx::query_scalar("SELECT allow_unverified FROM diet_settings").fetch_optional(db).await?.unwrap_or(false);
    Ok(Diet { exclude, allow_unverified })
}

pub(crate) fn routes() -> Router<App> {
    Router::new().route("/api/v1/household/diet", get(read).put(replace))
}

fn shown(d: &Diet) -> Value {
    json!({ "exclude": d.exclude, "allowUnverified": d.allow_unverified })
}

async fn read(State(app): State<App>) -> AppResult<Json<Value>> {
    Ok(Json(shown(&load(&app.db).await?)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DietBody {
    exclude: Vec<String>,
    allow_unverified: Option<bool>,
}

/// Replace the whole list (and optionally the unverified switch) at once.
async fn replace(State(app): State<App>, Json(body): Json<DietBody>) -> AppResult<Json<Value>> {
    let mut terms = BTreeSet::new();
    for raw in &body.exclude {
        terms.insert(clean_term(raw).ok_or(AppError::Invalid("each exclusion is 2-40 characters of plain text"))?);
    }
    if terms.len() > MAX_TERMS {
        return Err(AppError::Invalid("at most 30 exclusions"));
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM diet_exclusions").execute(&mut *tx).await?;
    for t in &terms {
        sqlx::query("INSERT INTO diet_exclusions (term) VALUES ($1)").bind(t).execute(&mut *tx).await?;
    }
    if let Some(a) = body.allow_unverified {
        sqlx::query("UPDATE diet_settings SET allow_unverified = $1, updated_at = now()").bind(a).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(shown(&load(&app.db).await?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diet(terms: &[&str]) -> Diet {
        Diet { exclude: terms.iter().map(|t| t.to_string()).collect(), allow_unverified: false }
    }

    fn known(allergens: Option<&[&str]>, ingredients: &[&str], names: &[&str]) -> Known {
        Known {
            allergens: allergens.map(|a| a.iter().map(|x| x.to_string()).collect()),
            traces: BTreeSet::new(),
            ingredients: ingredients.iter().map(|s| s.to_string()).collect(),
            names: names.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn no_exclusions_never_blocks_anything() {
        let none = diet(&[]);
        assert_eq!(check(&none, &known(Some(&["milk", "gluten"]), &["milk"], &[])), Verdict::Clear);
        assert_eq!(check(&none, &known(None, &[], &["Mystery"])), Verdict::Clear);
    }

    #[test]
    fn allergen_tags_and_traces_block() {
        let d = diet(&["dairy"]);
        assert!(matches!(check(&d, &known(Some(&["milk"]), &[], &[])), Verdict::Contains { .. }));
        let mut k = known(Some(&["gluten"]), &[], &[]);
        assert_eq!(check(&d, &k), Verdict::Clear);
        k.traces.insert("milk".into());
        assert_eq!(check(&d, &k), Verdict::Contains { term: "dairy".into(), why: "it may contain milk".into() });
    }

    #[test]
    fn ingredient_words_and_names_block_even_when_the_tags_are_silent() {
        let d = diet(&["milk"]);
        let k = known(Some(&["gluten"]), &["Wheat flour, WHEY powder, salt"], &[]);
        assert_eq!(check(&d, &k), Verdict::Contains { term: "milk".into(), why: "whey is in its ingredients".into() });
        let k = known(None, &[], &["Kroger Whole Milk"]);
        assert!(matches!(check(&d, &k), Verdict::Contains { .. }), "a name with milk in it is out");
        // Plant milks are not dairy (but an unknown one is unverified, not clear).
        assert_eq!(check(&d, &known(None, &[], &["Silk Coconut Milk"])), Verdict::Unverified);
        assert_eq!(check(&d, &known(Some(&[]), &["Oat Base (Water, Oats), oat milk"], &["Oatly Oat Milk"])), Verdict::Clear);
        // Whole words only: "button mushrooms" are not butter.
        assert_eq!(check(&diet(&["dairy"]), &known(None, &["button mushrooms"], &[])), Verdict::Clear);
    }

    #[test]
    fn nut_and_milk_words_that_hide_in_sweets_are_caught() {
        for word in ["praline paste", "marzipan", "gianduja", "chocolate with pralines"] {
            assert!(matches!(check(&diet(&["tree nuts"]), &known(Some(&[]), &[word], &[])), Verdict::Contains { .. }), "{word}");
        }
        for word in ["curds", "beta-lactoglobulin", "cheese curd"] {
            assert!(matches!(check(&diet(&["milk"]), &known(Some(&[]), &[word], &[])), Verdict::Contains { .. }), "{word}");
        }
    }

    #[test]
    fn plurals_and_multi_word_terms() {
        let d = diet(&["tree nuts"]);
        assert!(matches!(check(&d, &known(None, &["roasted Almonds, salt"], &[])), Verdict::Contains { .. }));
        assert!(matches!(check(&d, &known(Some(&["nuts"]), &[], &[])), Verdict::Contains { .. }));
        assert_eq!(check(&d, &known(Some(&[]), &["oats, honey"], &[])), Verdict::Clear);
        let shell = diet(&["shellfish"]);
        assert!(matches!(check(&shell, &known(Some(&["molluscs"]), &[], &[])), Verdict::Contains { .. }));
        assert!(matches!(check(&shell, &known(Some(&["crustaceans"]), &[], &[])), Verdict::Contains { .. }));
    }

    #[test]
    fn a_term_that_is_no_allergen_is_a_word_in_ingredients_and_name() {
        let d = diet(&["cilantro"]);
        assert!(matches!(check(&d, &known(None, &["tomatoes, onion, Cilantro"], &[])), Verdict::Contains { .. }));
        assert_eq!(check(&d, &known(None, &["tomatoes, onion"], &[])), Verdict::Clear);
    }

    #[test]
    fn nothing_known_is_unverified_and_only_offered_when_allowed() {
        let mut d = diet(&["peanut"]);
        let v = check(&d, &known(None, &[], &["Plain Crackers"]));
        assert_eq!(v, Verdict::Unverified);
        assert!(!offered(&d, &v));
        d.allow_unverified = true;
        assert!(offered(&d, &v));
        // Known to be clear on ingredients alone is verified.
        assert_eq!(check(&d, &known(None, &["flour, salt"], &[])), Verdict::Clear);
        // A hit is never offered, whatever the switch.
        let hit = check(&d, &known(Some(&["peanuts"]), &[], &[]));
        assert!(!offered(&d, &hit));
    }

    #[test]
    fn terms_are_cleaned() {
        assert_eq!(clean_term("  Tree   Nuts "), Some("tree nuts".into()));
        assert_eq!(clean_term("a"), None);
        assert_eq!(clean_term("bad\u{7}term"), None);
        assert_eq!(clean_term(&"x".repeat(41)), None);
    }
}
