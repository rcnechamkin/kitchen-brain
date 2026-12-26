//! Recipes without a model: reading ingredient lines, matching them to the
//! catalog, ranking "what can we make tonight", and pulling a recipe out of a
//! web page's JSON-LD. Everything here is plain rules, so the same stock and
//! recipes always give the same answer. SQL lives in `store.rs`.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::names;

// ---- ingredient lines -------------------------------------------------------

/// Words that say how much: dropped from the front of a line.
const UNITS: &[&str] = &[
    "cup",
    "cups",
    "c",
    "tablespoon",
    "tablespoons",
    "tbsp",
    "tbs",
    "tbsps",
    "teaspoon",
    "teaspoons",
    "tsp",
    "tsps",
    "oz",
    "ounce",
    "ounces",
    "fl",
    "lb",
    "lbs",
    "pound",
    "pounds",
    "g",
    "gram",
    "grams",
    "kg",
    "ml",
    "l",
    "liter",
    "liters",
    "litre",
    "litres",
    "quart",
    "quarts",
    "pint",
    "pints",
    "can",
    "cans",
    "jar",
    "jars",
    "clove",
    "cloves",
    "pinch",
    "pinches",
    "dash",
    "dashes",
    "package",
    "packages",
    "pkg",
    "packet",
    "packets",
    "bunch",
    "bunches",
    "slice",
    "slices",
    "stick",
    "sticks",
    "sprig",
    "sprigs",
    "handful",
    "handfuls",
    "head",
    "heads",
    "piece",
    "pieces",
    "bag",
    "bags",
    "box",
    "boxes",
    "bottle",
    "bottles",
    "container",
    "containers",
    "drop",
    "drops",
    "inch",
    "inches",
    "dozen",
    "of",
    "x",
    "a",
    "an",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
];

/// Words that say how it's cut or how big, not what it is.
const PREP: &[&str] = &[
    "chopped",
    "diced",
    "minced",
    "sliced",
    "grated",
    "shredded",
    "crushed",
    "beaten",
    "melted",
    "softened",
    "divided",
    "peeled",
    "seeded",
    "cubed",
    "halved",
    "quartered",
    "trimmed",
    "rinsed",
    "drained",
    "cooked",
    "uncooked",
    "fresh",
    "freshly",
    "finely",
    "roughly",
    "coarsely",
    "thinly",
    "large",
    "medium",
    "small",
    "extra",
    "about",
    "heaping",
    "level",
    "packed",
    "cold",
    "warm",
    "hot",
    "lightly",
    "good",
    "quality",
    "ripe",
    "very",
];

/// Out of the tap or the freezer: never a thing to buy or check, even though the
/// catalog has bottled Water and bags of Ice.
const FROM_THE_TAP: &[&str] = &["water", "ice", "ice cubes", "tap water", "boiling water", "hot water", "cold water", "warm water", "ice water"];

fn is_quantity(word: &str) -> bool {
    let w = word.trim_matches(|c: char| c == '(' || c == ')' || c == ',');
    !w.is_empty()
        && (w.chars().next().is_some_and(|c| c.is_ascii_digit() || "½¼¾⅓⅔⅛⅜⅝⅞".contains(c)))
        && w.chars().all(|c| c.is_ascii_alphanumeric() || "./-–½¼¾⅓⅔⅛⅜⅝⅞".contains(c))
}

/// One ingredient line, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// Names to look up, best first.
    pub candidates: Vec<String>,
    /// "to taste", "optional", "for serving": never counts as missing.
    pub optional: bool,
}

/// "2 (14 oz) cans diced tomatoes, drained" -> ["diced tomatoes", "tomatoes"].
/// Quantities, units, anything in brackets and anything after a comma are
/// dropped; "a or b" keeps a. Then the phrase as it is, the phrase without
/// size and prep words, and (for three words or more) its last two words.
pub fn read_line(line: &str) -> Reading {
    let lower = line.to_lowercase();
    let optional = ["optional", "to taste", "for serving", "for garnish", "to serve", "if you like"].iter().any(|w| lower.contains(w));
    let mut plain = String::with_capacity(lower.len());
    let mut depth = 0usize;
    for c in lower.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let head = plain.split([',', ';', ':']).next().unwrap_or("");
    let head = head.split(" or ").next().unwrap_or(head);
    let head: String = head.chars().map(|c| if c.is_alphanumeric() || c == '\'' || c == '-' || "½¼¾⅓⅔⅛⅜⅝⅞./–".contains(c) { c } else { ' ' }).collect();
    let mut words: Vec<&str> = head.split_whitespace().collect();
    while let Some(first) = words.first() {
        if is_quantity(first) || UNITS.contains(first) {
            words.remove(0);
        } else {
            break;
        }
    }
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |words: &[&str]| {
        let phrase = words.join(" ");
        if !phrase.is_empty() && !candidates.contains(&phrase) {
            candidates.push(phrase);
        }
    };
    push(&words);
    let core: Vec<&str> = words.iter().copied().filter(|w| !PREP.contains(w) && !is_quantity(w)).collect();
    push(&core);
    if core.len() >= 3 {
        push(&core[core.len() - 2..]);
    }
    Reading { candidates, optional }
}

/// A catalog item as far as recipes care.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub id: Uuid,
    pub name: String,
    #[serde(skip)]
    pub name_key: String,
    pub state: String,
    /// Where it goes when it's missing (its usual store), if it has one.
    pub usual_list_id: Option<Uuid>,
}

/// Every catalog item by its lookup key.
pub struct Catalog(HashMap<String, CatalogItem>);

impl Catalog {
    pub fn new(items: Vec<CatalogItem>) -> Self {
        Catalog(items.into_iter().map(|i| (i.name_key.clone(), i)).collect())
    }

    /// The catalog item a line means, if any: exact names and plural forms only, never a guess.
    pub fn match_line(&self, line: &str) -> (Option<&CatalogItem>, bool) {
        let reading = read_line(line);
        if reading.candidates.iter().any(|c| FROM_THE_TAP.contains(&c.as_str())) {
            return (None, reading.optional);
        }
        let found = reading.candidates.iter().find_map(|c| names::variants(c).iter().find_map(|k| self.0.get(k)));
        (found, reading.optional)
    }
}

/// How one line stands against the pantry.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    /// Stocked.
    Have,
    /// Some left: use it up.
    Low,
    /// Out: has to be bought.
    Missing,
    /// Nobody has said (UNKNOWN): look in the cupboard.
    Check,
    /// Not a catalog item ("water"), or optional: doesn't count either way.
    Untracked,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    pub line: String,
    pub need: Need,
    pub optional: bool,
    pub item: Option<CatalogItem>,
}

#[derive(Debug, Clone)]
pub struct Recipe {
    pub id: Uuid,
    pub name: String,
    pub ingredients: Vec<String>,
    pub steps: Vec<String>,
    pub serves: String,
    pub source_url: String,
    /// Start to eating, when someone said.
    pub minutes: Option<i32>,
    pub example: bool,
    /// The last day it was tonight's pick.
    pub last_made: Option<chrono::NaiveDate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeView {
    pub id: Uuid,
    pub name: String,
    pub lines: Vec<LineView>,
    pub steps: Vec<String>,
    pub serves: String,
    pub source_url: String,
    /// Start to eating, when someone said.
    pub minutes: Option<i32>,
    pub example: bool,
    pub last_made: Option<chrono::NaiveDate>,
    /// "ready" (nothing missing, nothing to check), "check" (nothing missing) or "short".
    pub status: &'static str,
    pub have: usize,
    pub low: usize,
    pub missing: usize,
    pub check: usize,
    pub untracked: usize,
    /// Have lines whose item's own buying rhythm says it should be gone by now (see
    /// `replenish::shaky`). Only breaks ties in `rank_with`; not sent.
    #[serde(skip)]
    pub shaky: usize,
}

pub fn view(r: &Recipe, catalog: &Catalog) -> RecipeView {
    let lines: Vec<LineView> = r
        .ingredients
        .iter()
        .map(|line| {
            let (item, optional) = catalog.match_line(line);
            let need = match (item.map(|i| i.state.as_str()), optional) {
                (None, _) | (_, true) => Need::Untracked,
                (Some("STOCKED"), _) => Need::Have,
                (Some("LOW"), _) => Need::Low,
                (Some("OUT"), _) => Need::Missing,
                _ => Need::Check,
            };
            LineView { line: line.clone(), need, optional, item: item.cloned() }
        })
        .collect();
    let count = |n: Need| lines.iter().filter(|l| l.need == n).count();
    let (missing, check) = (count(Need::Missing), count(Need::Check));
    RecipeView {
        id: r.id,
        name: r.name.clone(),
        steps: r.steps.clone(),
        serves: r.serves.clone(),
        source_url: r.source_url.clone(),
        minutes: r.minutes,
        example: r.example,
        last_made: r.last_made,
        status: if missing > 0 {
            "short"
        } else if check > 0 {
            "check"
        } else {
            "ready"
        },
        have: count(Need::Have),
        low: count(Need::Low),
        missing,
        check,
        untracked: count(Need::Untracked),
        shaky: 0,
        lines,
    }
}

/// "What can we make tonight", best first: fewest things to buy, then fewest to
/// check, then the most low things used up, then the one not made for longest,
/// then A to Z. No model and no randomness: the same pantry gives the same order.
pub fn rank(views: Vec<RecipeView>) -> Vec<RecipeView> {
    rank_with(views, &std::collections::HashSet::new())
}

/// `rank`, plus one tie-breaker: when two recipes are level on missing, check and low, the one
/// leaning on fewer "Have" items that their buying rhythm says should be gone by now comes
/// first (`shaky`: the Haves that are least certain). It never moves a recipe past one that
/// needs fewer things; with an empty set it is exactly `rank`.
pub fn rank_with(mut views: Vec<RecipeView>, shaky: &std::collections::HashSet<Uuid>) -> Vec<RecipeView> {
    for v in &mut views {
        v.shaky = v.lines.iter().filter(|l| l.need == Need::Have && l.item.as_ref().is_some_and(|i| shaky.contains(&i.id))).count();
    }
    views.sort_by(|a, b| {
        a.missing
            .cmp(&b.missing)
            .then(a.check.cmp(&b.check))
            .then(b.low.cmp(&a.low))
            .then(a.shaky.cmp(&b.shaky))
            .then(a.last_made.cmp(&b.last_made))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    views
}

/// The compact "what can we make" answer for other programs, from an already
/// ranked list: `{recipes: [{id, name, status, missing, low, check}], hintMatched}`.
/// `missing` / `low` / `check` are the catalog names on those lines.
pub fn makeable(ranked: &[RecipeView], hint: Option<&str>, limit: usize) -> serde_json::Value {
    let wanted = hint.map(|h| h.to_lowercase());
    let matches = |r: &RecipeView| -> bool {
        match &wanted {
            None => true,
            Some(h) => r.name.to_lowercase().contains(h.as_str()) || r.lines.iter().any(|l| l.line.to_lowercase().contains(h.as_str())),
        }
    };
    let hinted: Vec<&RecipeView> = ranked.iter().filter(|r| matches(r)).collect();
    let hint_matched = wanted.is_none() || !hinted.is_empty();
    let pool: Vec<&RecipeView> = if hint_matched { hinted } else { ranked.iter().collect() };
    let names = |r: &RecipeView, need: Need| -> Vec<String> {
        r.lines.iter().filter(|l| l.need == need).map(|l| l.item.as_ref().map(|i| i.name.clone()).unwrap_or_else(|| l.line.clone())).collect()
    };
    let recipes: Vec<serde_json::Value> = pool
        .into_iter()
        .take(limit)
        .map(|r| {
            serde_json::json!({
                "id": r.id, "name": r.name, "status": r.status,
                "missing": names(r, Need::Missing), "low": names(r, Need::Low), "check": names(r, Need::Check),
            })
        })
        .collect();
    serde_json::json!({ "recipes": recipes, "hintMatched": hint_matched, "total": ranked.len() })
}

// ---- made-up examples -------------------------------------------------------

/// Example recipes, made up for this app (not anyone's household data). Added
/// only when someone asks for them (POST /api/v1/recipes/examples), marked as
/// examples, and deletable like any other.
pub const EXAMPLES: &[(&str, &str, &[&str], &[&str])] = &[
    (
        "Pancakes",
        "4",
        &["1 1/2 cups flour", "2 tbsp sugar", "2 tsp baking powder", "1 1/4 cups milk", "1 egg", "3 tbsp butter, melted", "maple syrup, for serving"],
        &[
            "Whisk the dry things together.",
            "Whisk in the milk, egg and butter until just mixed.",
            "Cook ladlefuls on a hot pan until bubbles show, then flip.",
        ],
    ),
    (
        "Tomato pasta",
        "4",
        &["1 lb pasta", "2 tbsp olive oil", "3 cloves garlic, sliced", "1 (28 oz) can crushed tomatoes", "salt, to taste", "parmesan, for serving"],
        &["Boil the pasta.", "Warm the garlic in the oil, add the tomatoes and simmer 15 minutes.", "Toss with the pasta."],
    ),
    (
        "Chicken tacos",
        "4",
        &["1 lb chicken thighs", "1 tbsp taco seasoning", "8 tortillas", "1 onion, diced", "2 limes", "salsa", "cilantro, optional"],
        &["Season and cook the chicken, then slice.", "Warm the tortillas.", "Fill with chicken, onion, salsa and a squeeze of lime."],
    ),
    (
        "Fried rice",
        "3",
        &["3 cups cooked rice", "2 eggs", "1 cup frozen peas", "2 green onions, sliced", "2 tbsp soy sauce", "1 tbsp vegetable oil"],
        &["Scramble the eggs in the oil and set aside.", "Fry the rice and peas until hot.", "Stir in the eggs, soy sauce and green onions."],
    ),
    (
        "Grilled cheese",
        "2",
        &["4 slices bread", "4 slices cheddar cheese", "2 tbsp butter"],
        &["Butter the outsides of the bread.", "Fill with cheese and cook in a pan until golden on both sides."],
    ),
    (
        "Black bean chili",
        "6",
        &[
            "1 tbsp olive oil",
            "1 onion, chopped",
            "2 (15 oz) cans black beans, drained",
            "1 (28 oz) can diced tomatoes",
            "2 tbsp chili powder",
            "1 tsp cumin",
            "sour cream, optional",
        ],
        &["Soften the onion in the oil.", "Add everything else and simmer 30 minutes."],
    ),
];

// ---- importing a recipe page ------------------------------------------------

/// A recipe read from a page, for a person to look over before it is saved.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub name: String,
    pub ingredients: Vec<String>,
    pub steps: Vec<String>,
    pub serves: String,
    pub source_url: String,
    /// The page's own total, or prep and cooking added up.
    pub minutes: Option<i32>,
}

pub const MAX_LINES: usize = 80;
pub const MAX_LINE: usize = 300;
pub const MAX_STEP: usize = 2000;

/// "&amp;" -> "&", "&#39;" -> "'", tags dropped, spaces squeezed.
pub fn plain_text(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                no_tags.push(' ');
            }
            _ if !in_tag => no_tags.push(c),
            _ => {}
        }
    }
    let mut out = String::with_capacity(no_tags.len());
    let mut rest = no_tags.as_str();
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "frac12" => Some('½'),
                "frac14" => Some('¼'),
                "frac34" => Some('¾'),
                "deg" => Some('°'),
                _ => {
                    let num = name.strip_prefix('#')?;
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => num.parse().ok()?,
                    };
                    char::from_u32(code)
                }
            }?;
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clip(s: String, most: usize) -> String {
    if s.chars().count() <= most {
        s
    } else {
        s.chars().take(most).collect()
    }
}

fn is_recipe(v: &Value) -> bool {
    match &v["@type"] {
        Value::String(t) => t == "Recipe" || t.ends_with("/Recipe"),
        Value::Array(ts) => ts.iter().any(|t| t.as_str().is_some_and(|t| t == "Recipe" || t.ends_with("/Recipe"))),
        _ => false,
    }
}

fn find_recipe(v: &Value, depth: usize) -> Option<&Value> {
    if depth > 6 {
        return None;
    }
    match v {
        Value::Object(map) => {
            if is_recipe(v) {
                return Some(v);
            }
            ["@graph", "mainEntity", "mainEntityOfPage", "itemListElement"].iter().filter_map(|k| map.get(*k)).find_map(|child| find_recipe(child, depth + 1))
        }
        Value::Array(items) => items.iter().find_map(|child| find_recipe(child, depth + 1)),
        _ => None,
    }
}

fn texts(v: &Value, out: &mut Vec<String>, depth: usize) {
    if depth > 5 || out.len() >= MAX_LINES {
        return;
    }
    match v {
        Value::String(s) => {
            for part in s.split('\n') {
                let t = plain_text(part);
                if !t.is_empty() {
                    out.push(t);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| texts(i, out, depth + 1)),
        Value::Object(map) => {
            // HowToSection: its steps. HowToStep: its text (or name).
            if let Some(list) = map.get("itemListElement") {
                texts(list, out, depth + 1);
            } else if let Some(t) = map.get("text").or_else(|| map.get("name")) {
                texts(t, out, depth + 1);
            }
        }
        _ => {}
    }
}

/// "PT1H30M" -> 90. Days count, seconds don't. None for anything else, or nothing at all.
fn iso_minutes(v: &Value) -> Option<i32> {
    let rest = v.as_str()?.trim().strip_prefix('P')?;
    let (mut total, mut digits, mut clock) = (0i32, String::new(), false);
    for c in rest.chars() {
        match c {
            'T' => clock = true,
            '0'..='9' if digits.len() < 5 => digits.push(c),
            _ => {
                let n: i32 = std::mem::take(&mut digits).parse().ok()?;
                total += match (c, clock) {
                    ('D', false) => n.checked_mul(1440)?,
                    ('H', true) => n.checked_mul(60)?,
                    ('M', true) => n,
                    ('S', true) => 0,
                    _ => return None,
                };
            }
        }
    }
    (digits.is_empty() && (1..=1440).contains(&total)).then_some(total)
}

fn total_minutes(recipe: &Value) -> Option<i32> {
    let parts = || match (iso_minutes(&recipe["prepTime"]), iso_minutes(&recipe["cookTime"])) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)).filter(|m| *m <= 1440),
    };
    iso_minutes(&recipe["totalTime"]).or_else(parts)
}

/// The page's schema.org Recipe (JSON-LD), as a draft. None if there isn't one.
pub fn draft_from_html(html: &str, url: &str) -> Option<Draft> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("<script") {
        let open = from + at;
        let Some(tag_end) = lower[open..].find('>').map(|e| open + e + 1) else { break };
        let Some(close) = lower[tag_end..].find("</script").map(|c| tag_end + c) else { break };
        from = close;
        if !lower[open..tag_end].contains("ld+json") {
            continue;
        }
        let body = html[tag_end..close].trim().trim_start_matches("<!--").trim_end_matches("-->");
        let Ok(json) = serde_json::from_str::<Value>(body) else { continue };
        let Some(recipe) = find_recipe(&json, 0) else { continue };
        let name = clip(recipe["name"].as_str().map(plain_text).unwrap_or_default(), 120);
        let mut ingredients = Vec::new();
        texts(recipe.get("recipeIngredient").or_else(|| recipe.get("ingredients")).unwrap_or(&Value::Null), &mut ingredients, 0);
        let mut steps = Vec::new();
        texts(recipe.get("recipeInstructions").unwrap_or(&Value::Null), &mut steps, 0);
        let serves = match &recipe["recipeYield"] {
            Value::String(s) => plain_text(s),
            Value::Number(n) => n.to_string(),
            Value::Array(a) => a.iter().find_map(|y| y.as_str().map(plain_text).or_else(|| y.as_i64().map(|n| n.to_string()))).unwrap_or_default(),
            _ => String::new(),
        };
        if name.is_empty() && ingredients.is_empty() {
            continue;
        }
        return Some(Draft {
            name: if name.is_empty() { "Imported recipe".into() } else { name },
            ingredients: ingredients.into_iter().take(MAX_LINES).map(|l| clip(l, MAX_LINE)).collect(),
            steps: steps.into_iter().take(MAX_LINES).map(|s| clip(s, MAX_STEP)).collect(),
            serves: clip(serves, 40),
            source_url: url.to_string(),
            minutes: total_minutes(recipe),
        });
    }
    None
}

/// Only ordinary public internet addresses. A recipe link must never reach the
/// house: not the LAN, not Tailscale (100.64/10), not this machine.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_v4(v4);
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64
                || s[0] == 0x2002 // 6to4
                || (s[0] == 0x2001 && s[1] == 0)) // Teredo
        }
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT, Tailscale
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

/// Is this a link we would fetch? http(s), default port, no credentials.
pub fn check_url(raw: &str) -> AppResult<reqwest::Url> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| AppError::Invalid("that isn't a web address"))?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::Invalid("only http and https links can be imported"));
    }
    if url.port().is_some() || url.host_str().is_none() {
        return Err(AppError::Invalid("only ordinary public web pages can be imported"));
    }
    if let Ok(ip) = url.host_str().unwrap_or("").trim_matches(['[', ']']).parse::<IpAddr>() {
        if !public_ip(ip) {
            return Err(AppError::Invalid("only ordinary public web pages can be imported"));
        }
    }
    Ok(url)
}

const MAX_PAGE: usize = 3 * 1024 * 1024;

/// Fetch a recipe page: each hop's address is looked up, checked to be public and
/// pinned (so a second DNS answer can't point it at the house), at most three
/// redirects, ten seconds, 3 MB.
pub async fn fetch_page(raw: &str) -> AppResult<String> {
    let mut url = check_url(raw)?;
    let refused = || AppError::Invalid("only ordinary public web pages can be imported");
    let failed = || AppError::Invalid("couldn't fetch that page");
    for _ in 0..4 {
        let host = url.host_str().ok_or_else(refused)?.trim_matches(['[', ']']).to_string();
        let port = url.port_or_known_default().ok_or_else(refused)?;
        let addrs: Vec<std::net::SocketAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![(ip, port).into()],
            Err(_) => tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host.as_str(), port)))
                .await
                .map_err(|_| failed())?
                .map_err(|_| failed())?
                .collect(),
        };
        if addrs.is_empty() || !addrs.iter().all(|a| public_ip(a.ip())) {
            return Err(refused());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .resolve(&host, addrs[0])
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent("KitchenBrain/0.2 (recipe import)")
            .build()
            .map_err(|_| failed())?;
        let mut res = client.get(url.clone()).header("accept", "text/html,application/xhtml+xml").send().await.map_err(|_| failed())?;
        if res.status().is_redirection() {
            let next = res.headers().get("location").and_then(|l| l.to_str().ok()).ok_or_else(failed)?;
            url = check_url(url.join(next).map_err(|_| failed())?.as_str())?;
            continue;
        }
        if !res.status().is_success() {
            return Err(failed());
        }
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| failed())? {
            if body.len() + chunk.len() > MAX_PAGE {
                return Err(AppError::Invalid("that page is too big"));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(String::from_utf8_lossy(&body).into_owned());
    }
    Err(failed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, state: &str) -> CatalogItem {
        CatalogItem { id: Uuid::new_v4(), name: name.into(), name_key: names::key(name), state: state.into(), usual_list_id: None }
    }

    #[test]
    fn lines_lose_amounts_units_and_prep() {
        assert_eq!(read_line("2 (14 oz) cans diced tomatoes, drained").candidates, vec!["diced tomatoes", "tomatoes"]);
        assert_eq!(read_line("1 1/2 cups flour").candidates, vec!["flour"]);
        assert_eq!(read_line("½ cup milk").candidates, vec!["milk"]);
        assert_eq!(read_line("3 large eggs").candidates, vec!["large eggs", "eggs"]);
        assert_eq!(read_line("butter or margarine").candidates, vec!["butter"]);
        assert_eq!(read_line("1 lb boneless skinless chicken breasts").candidates[0], "boneless skinless chicken breasts");
        assert!(read_line("1 lb boneless skinless chicken breasts").candidates.contains(&"chicken breasts".to_string()));
        assert!(read_line("salt, to taste").optional);
        assert!(!read_line("2 eggs").optional);
        assert!(read_line("").candidates.is_empty());
    }

    #[test]
    fn matching_is_exact_or_nothing() {
        let catalog = Catalog::new(vec![item("Eggs", "STOCKED"), item("Milk", "OUT"), item("Flour", "UNKNOWN"), item("Diced Tomatoes", "LOW")]);
        assert_eq!(catalog.match_line("2 eggs").0.unwrap().name, "Eggs");
        assert_eq!(catalog.match_line("1 egg").0.unwrap().name, "Eggs");
        assert_eq!(catalog.match_line("1 can diced tomatoes").0.unwrap().name, "Diced Tomatoes");
        // Coconut milk is not milk: no single-word guessing.
        assert!(catalog.match_line("1 can coconut milk").0.is_none());
        assert!(catalog.match_line("2 cups water").0.is_none());
        let with_water = Catalog::new(vec![item("Water", "UNKNOWN"), item("Ice", "OUT")]);
        assert!(with_water.match_line("2 cups warm water").0.is_none());
        assert!(with_water.match_line("ice").0.is_none());
    }

    fn recipe(name: &str, lines: &[&str]) -> Recipe {
        Recipe {
            id: Uuid::new_v4(),
            name: name.into(),
            ingredients: lines.iter().map(|s| s.to_string()).collect(),
            steps: vec![],
            serves: String::new(),
            source_url: String::new(),
            minutes: None,
            example: false,
            last_made: None,
        }
    }

    #[test]
    fn what_we_can_make_ranks_by_what_is_missing() {
        let catalog = Catalog::new(vec![item("Eggs", "STOCKED"), item("Milk", "OUT"), item("Flour", "UNKNOWN"), item("Rice", "LOW"), item("Bread", "STOCKED")]);
        let views = vec![
            view(&recipe("Pancakes", &["2 cups flour", "1 cup milk", "2 eggs"]), &catalog),
            view(&recipe("Toast", &["2 slices bread", "butter, optional"]), &catalog),
            view(&recipe("Egg fried rice", &["2 eggs", "3 cups rice", "water"]), &catalog),
        ];
        let ranked = rank(views);
        let order: Vec<&str> = ranked.iter().map(|v| v.name.as_str()).collect();
        // Both ready; the one that uses up low rice first. Pancakes need milk.
        assert_eq!(order, vec!["Egg fried rice", "Toast", "Pancakes"]);
        assert_eq!(ranked[0].status, "ready");
        assert_eq!(ranked[0].low, 1);
        assert_eq!(ranked[0].untracked, 1);
        assert_eq!(ranked[2].status, "short");
        assert_eq!((ranked[2].missing, ranked[2].check, ranked[2].have), (1, 1, 1));
        // The same input always gives the same order.
        let again = rank(ranked.clone());
        assert_eq!(again.iter().map(|v| v.name.clone()).collect::<Vec<_>>(), ranked.iter().map(|v| v.name.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn a_page_s_json_ld_becomes_a_draft() {
        let html = r#"<html><head><script type="application/ld+json">
          {"@context":"https://schema.org","@graph":[{"@type":"WebPage","name":"x"},
            {"@type":["Recipe"],"name":"Lemon &amp; Herb Rice","recipeYield":["4","4 servings"],
             "recipeIngredient":["1 cup rice","2 cups water","1 lemon, zested"],
             "recipeInstructions":[{"@type":"HowToSection","name":"Cook","itemListElement":[
                {"@type":"HowToStep","text":"Rinse the rice."},{"@type":"HowToStep","text":"Simmer <b>18</b> minutes."}]}]}]}
        </script></head><body><script>var x = "<script type='application/ld+json'>";</script></body></html>"#;
        let d = draft_from_html(html, "https://example.com/r").unwrap();
        assert_eq!(d.name, "Lemon & Herb Rice");
        assert_eq!(d.serves, "4");
        for (json, minutes) in [
            (serde_json::json!({"totalTime": "PT1H30M", "cookTime": "PT5M"}), Some(90)),
            (serde_json::json!({"prepTime": "PT10M", "cookTime": "PT15M"}), Some(25)),
            (serde_json::json!({"totalTime": "P0DT0H25M"}), Some(25)),
            (serde_json::json!({"totalTime": "PT0M"}), None),
            (serde_json::json!({"totalTime": "P1M"}), None),
            (serde_json::json!({"totalTime": "P99999D"}), None),
            (serde_json::json!({"totalTime": "25 minutes"}), None),
            (serde_json::json!({}), None),
        ] {
            assert_eq!(total_minutes(&json), minutes, "{json}");
        }
        assert_eq!(d.ingredients, vec!["1 cup rice", "2 cups water", "1 lemon, zested"]);
        assert_eq!(d.steps, vec!["Rinse the rice.", "Simmer 18 minutes."]);
        assert!(draft_from_html("<html><script type=\"application/ld+json\">{\"@type\":\"Article\"}</script></html>", "u").is_none());
        assert!(draft_from_html("<html>no recipe</html>", "u").is_none());
        let text = r#"<script type="application/ld+json">{"@type":"Recipe","name":"Soup","recipeInstructions":"Chop.\nBoil.","recipeIngredient":["1 &frac12; cups stock"]}</script>"#;
        let d = draft_from_html(text, "u").unwrap();
        assert_eq!(d.steps, vec!["Chop.", "Boil."]);
        assert_eq!(d.ingredients, vec!["1 ½ cups stock"]);
    }

    #[test]
    fn only_public_addresses_are_fetched() {
        for bad in [
            "127.0.0.1",
            "10.0.0.144",
            "192.168.1.5",
            "172.20.0.1",
            "100.101.102.103",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!public_ip(bad.parse().unwrap()), "{bad}");
        }
        for good in ["93.184.216.34", "2606:2800:220:1::1"] {
            assert!(public_ip(good.parse().unwrap()), "{good}");
        }
        assert!(check_url("https://example.com/recipe").is_ok());
        for bad in [
            "ftp://example.com",
            "https://user:pw@example.com/",
            "http://example.com:8600/",
            "http://10.0.0.144/",
            "http://[::1]/",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }
}
