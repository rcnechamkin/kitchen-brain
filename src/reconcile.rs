//! When sources disagree about a product (Kroger says "64 fl oz", Open Food Facts "1.89 L",
//! FoodData Central "32 ONZ"), keep every value with its source and a confidence, pick the
//! one to show by a fixed rule, and say there is a conflict. Pure functions, no database,
//! no model: the same claims always give the same display value.
//!
//! Confidence is a source prior (how far that kind of source is trusted for a store-shelf
//! product) plus a small bonus for each other source that agrees. The priors are an
//! assumption, written down here and nowhere else:
//!   kroger 0.90  the listing of the very product the store sells, today
//!   fdc    0.85  the manufacturer's own label data (GDSN), via USDA
//!   off    0.60  community-edited, often right, sometimes stale
//! An agreeing source adds 0.05, capped at 0.99. The display value is the claim with the
//! highest confidence; a tie goes to the higher prior, then the earlier source name, then
//! the value's text, so nothing depends on the order claims arrive in.

use std::collections::BTreeSet;

use serde::Serialize;

/// How far a source is trusted before anything else is known (see the module doc), in
/// thousandths so that ties are exact.
pub fn prior_pm(source: &str) -> u32 {
    match source {
        "kroger" => 900,
        "fdc" => 850,
        "off" => 600,
        _ => 500,
    }
}

const AGREE_BONUS_PM: u32 = 50;
const CAP_PM: u32 = 990;

// ---------------------------------------------------------------------------
// Package sizes.
// ---------------------------------------------------------------------------

/// What a size counts: grams, millilitres or units. A bare "oz" is either weight or fluid
/// (a 32 oz carton of broth is fluid; 32 oz of rice is weight), so it is its own kind and
/// compares with both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Mass,
    Volume,
    Count,
    Oz,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub dim: Dim,
    /// Grams, millilitres or units (a bare oz as grams).
    pub base: f64,
}

/// How a size compares with another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// The same package (within rounding: 64 fl oz and 1.89 L).
    Same,
    /// Within a third either way.
    Close,
    /// Within double or half.
    Other,
    /// Not comparable (weight against count) or more than double apart.
    Incompatible,
}

fn unit(word: &str) -> Option<(Dim, f64)> {
    Some(match word {
        "g" | "gram" | "grams" | "gr" => (Dim::Mass, 1.0),
        "kg" | "kilogram" | "kilograms" => (Dim::Mass, 1000.0),
        "lb" | "lbs" | "pound" | "pounds" => (Dim::Mass, 453.592),
        "oz" | "ounce" | "ounces" | "onz" => (Dim::Oz, 28.3495),
        "ml" | "milliliter" | "milliliters" | "millilitre" => (Dim::Volume, 1.0),
        "l" | "ltr" | "liter" | "liters" | "litre" | "litres" => (Dim::Volume, 1000.0),
        "floz" => (Dim::Volume, 29.5735),
        "pt" | "pint" | "pints" => (Dim::Volume, 473.176),
        "qt" | "quart" | "quarts" => (Dim::Volume, 946.353),
        "gal" | "gallon" | "gallons" => (Dim::Volume, 3785.41),
        "ct" | "count" | "ea" | "each" | "pk" | "pack" | "pc" | "pcs" | "piece" | "pieces" => (Dim::Count, 1.0),
        "dozen" | "dz" => (Dim::Count, 12.0),
        _ => return None,
    })
}

/// A number at `i`: "12", "1.5", "1/2", "1 1/2". Returns it and where it ended.
fn number(c: &[char], mut i: usize) -> Option<(f64, usize)> {
    let digits = |mut j: usize| {
        let start = j;
        while j < c.len() && (c[j].is_ascii_digit() || (c[j] == '.' && j > start && j + 1 < c.len() && c[j + 1].is_ascii_digit())) {
            j += 1;
        }
        (j > start).then(|| (c[start..j].iter().collect::<String>(), j))
    };
    let (first, j) = digits(i)?;
    let mut value: f64 = first.parse().ok()?;
    i = j;
    // "a/b", or "whole a/b".
    let frac = |from: usize| -> Option<(f64, usize)> {
        if from < c.len() && c[from] == '/' {
            let (den, end) = digits(from + 1)?;
            let den: f64 = den.parse().ok()?;
            (den != 0.0).then_some((den, end))
        } else {
            None
        }
    };
    if let Some((den, end)) = frac(i) {
        value /= den;
        i = end;
    } else if i + 1 < c.len() && c[i] == ' ' {
        if let Some((num, j2)) = digits(i + 1) {
            if let Some((den, end)) = frac(j2) {
                value += num.parse::<f64>().ok()? / den;
                i = end;
            }
        }
    }
    Some((value, i))
}

/// The first package size in a string as written by a retailer or database: "64 fl oz",
/// "1/2 gallon", "439 g (15.5 oz)", "6 x 12 fl oz", "12 ct", "32.0 ONZ". None when no
/// number with a known unit is in it.
pub fn parse_size(text: &str) -> Option<Size> {
    let lower = text.to_lowercase();
    let c: Vec<char> = lower.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let Some((mut value, mut end)) = number(&c, i) else {
            i += 1;
            continue;
        };
        if i > 0 && (c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '.') {
            // Part of a word or a longer number ("2%" is fine, "b12" is not a size).
            i = end;
            continue;
        }
        // "6 x 12 fl oz": a multiplier first.
        let mut j = end;
        while j < c.len() && c[j] == ' ' {
            j += 1;
        }
        if j < c.len() && c[j] == 'x' {
            j += 1;
            while j < c.len() && c[j] == ' ' {
                j += 1;
            }
            if let Some((v2, e2)) = number(&c, j) {
                value *= v2;
                end = e2;
            }
        }
        let mut k = end;
        while k < c.len() && c[k] == ' ' {
            k += 1;
        }
        let word_at = |from: usize| -> (String, usize) {
            let mut e = from;
            while e < c.len() && (c[e].is_ascii_alphabetic() || c[e] == '.') {
                e += 1;
            }
            (c[from..e].iter().filter(|ch| **ch != '.').collect(), e)
        };
        let (mut word, mut wend) = word_at(k);
        if word == "fl" || word == "fluid" {
            let mut s = wend;
            while s < c.len() && c[s] == ' ' {
                s += 1;
            }
            let (next, e2) = word_at(s);
            if next == "oz" || next == "ounce" || next == "ounces" {
                word = "floz".into();
                wend = e2;
            }
        }
        if let Some((dim, per)) = unit(&word) {
            return Some(Size { dim, base: value * per });
        }
        i = wend.max(end);
    }
    None
}

/// How two sizes compare. A bare oz against grams or millilitres allows 6% more, because
/// an ounce of water weighs about an ounce but broth, milk and oil do not quite.
pub fn fit(a: Size, b: Size) -> Fit {
    let mixed = |x: Dim, y: Dim| x == Dim::Oz && matches!(y, Dim::Mass | Dim::Volume) || y == Dim::Oz && matches!(x, Dim::Mass | Dim::Volume);
    if a.dim != b.dim && !mixed(a.dim, b.dim) {
        return Fit::Incompatible;
    }
    if a.base <= 0.0 || b.base <= 0.0 {
        return Fit::Incompatible;
    }
    let ratio = a.base.max(b.base) / a.base.min(b.base);
    let slack = if mixed(a.dim, b.dim) { 0.06 } else { 0.0 };
    if ratio <= 1.02 + slack {
        Fit::Same
    } else if ratio <= 1.34 {
        Fit::Close
    } else if ratio <= 2.0 {
        Fit::Other
    } else {
        Fit::Incompatible
    }
}

// ---------------------------------------------------------------------------
// Claims and fields.
// ---------------------------------------------------------------------------

/// One source's value for a product's name, brand or size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub source: String,
    pub value: String,
}

/// A value that was claimed, who claimed it, and how far to believe it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    pub source: String,
    pub value: String,
    pub confidence: f64,
}

/// What to show, every claim, and whether they disagree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub display: Option<Candidate>,
    pub candidates: Vec<Candidate>,
    pub conflict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Name,
    Brand,
    Size,
}

const STOP: [&str; 14] = ["the", "of", "and", "a", "with", "oz", "fl", "ct", "lb", "gal", "pack", "g", "ml", "l"];

pub fn words(s: &str) -> BTreeSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !STOP.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// Whether two values for the same field say the same thing.
pub fn agree(kind: Kind, a: &str, b: &str) -> bool {
    match kind {
        Kind::Size => match (parse_size(a), parse_size(b)) {
            (Some(x), Some(y)) => fit(x, y) == Fit::Same,
            _ => squash(a) == squash(b),
        },
        Kind::Brand => {
            let (x, y) = (squash(a), squash(b));
            !x.is_empty() && !y.is_empty() && (x == y || x.contains(&y) || y.contains(&x))
        }
        Kind::Name => {
            let (x, y) = (words(a), words(b));
            let small = x.len().min(y.len());
            small > 0 && x.intersection(&y).count() * 10 >= small * 6
        }
    }
}

fn squash(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Reconcile every claim for one field. Claims with an empty value are unknown, not
/// claims, and are dropped. A source claiming twice counts once (its first).
pub fn reconcile(kind: Kind, claims: &[Claim]) -> Field {
    let mut seen = BTreeSet::new();
    let claims: Vec<&Claim> = claims.iter().filter(|c| !c.value.trim().is_empty() && seen.insert(c.source.clone())).collect();
    let mut scored: Vec<(u32, Candidate)> = claims
        .iter()
        .map(|c| {
            let agreeing = claims.iter().filter(|o| o.source != c.source && agree(kind, &c.value, &o.value)).count() as u32;
            let pm = (prior_pm(&c.source) + AGREE_BONUS_PM * agreeing).min(CAP_PM);
            (pm, Candidate { source: c.source.clone(), value: c.value.trim().to_string(), confidence: f64::from(pm) / 1000.0 })
        })
        .collect();
    // Best first, by the fixed rule.
    scored.sort_by(|(pa, a), (pb, b)| {
        pb.cmp(pa).then(prior_pm(&b.source).cmp(&prior_pm(&a.source))).then(a.source.cmp(&b.source)).then(a.value.cmp(&b.value))
    });
    let candidates: Vec<Candidate> = scored.into_iter().map(|(_, c)| c).collect();
    let conflict = candidates.iter().skip(1).any(|c| !agree(kind, &candidates[0].value, &c.value));
    Field { display: candidates.first().cloned(), candidates, conflict }
}

// ---------------------------------------------------------------------------
// Nutrition.
// ---------------------------------------------------------------------------

/// The nutrients whose per-100 g values differ between two sources by more than 15% (and
/// by more than a rounding crumb), sorted. Nutrients only one source has are not conflicts.
pub fn nutrition_conflicts(a: &std::collections::BTreeMap<String, f64>, b: &std::collections::BTreeMap<String, f64>) -> Vec<String> {
    a.iter()
        .filter_map(|(k, x)| b.get(k).map(|y| (k, *x, *y)))
        .filter(|(_, x, y)| {
            let (lo, hi) = (x.min(*y), x.max(*y));
            hi - lo > 0.5 && hi > lo * 1.15
        })
        .map(|(k, _, _)| k.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(source: &str, value: &str) -> Claim {
        Claim { source: source.into(), value: value.into() }
    }

    #[test]
    fn sizes_read_the_way_stores_write_them() {
        let g = |s: &str| parse_size(s).map(|x| (x.dim, (x.base * 10.0).round() / 10.0));
        assert_eq!(g("64 fl oz"), Some((Dim::Volume, 1892.7)));
        assert_eq!(g("1/2 gallon"), Some((Dim::Volume, 1892.7)));
        assert_eq!(g("1 1/2 gal"), Some((Dim::Volume, 5678.1)));
        assert_eq!(g("32.0 ONZ"), Some((Dim::Oz, 907.2)));
        assert_eq!(g("32oz"), Some((Dim::Oz, 907.2)));
        assert_eq!(g("439 g (15.5 oz)"), Some((Dim::Mass, 439.0)));
        assert_eq!(g("12 ct"), Some((Dim::Count, 12.0)));
        assert_eq!(g("6 x 12 fl oz"), Some((Dim::Volume, 2129.3)));
        assert_eq!(g("1.89 L"), Some((Dim::Volume, 1890.0)));
        assert_eq!(g("1 lb"), Some((Dim::Mass, 453.6)));
        assert_eq!(g("Fl. Oz. 16"), None, "the number has to come before the unit");
        assert_eq!(g(""), None);
        assert_eq!(g("vitamin b12"), None);
        assert_eq!(g("2% milk"), None);
    }

    #[test]
    fn sizes_compare_by_what_they_hold() {
        let s = |t: &str| parse_size(t).unwrap();
        assert_eq!(fit(s("64 fl oz"), s("1.89 L")), Fit::Same);
        assert_eq!(fit(s("32 oz"), s("946 ml")), Fit::Same, "a bare oz may be fluid");
        assert_eq!(fit(s("32 oz"), s("907 g")), Fit::Same);
        assert_eq!(fit(s("32 oz"), s("14.5 oz")), Fit::Incompatible);
        assert_eq!(fit(s("32 oz"), s("20 oz")), Fit::Other);
        assert_eq!(fit(s("12 ct"), s("18 ct")), Fit::Other);
        assert_eq!(fit(s("12 ct"), s("16 ct")), Fit::Close);
        assert_eq!(fit(s("12 ct"), s("32 oz")), Fit::Incompatible);
        assert_eq!(fit(s("64 fl oz"), s("500 g")), Fit::Incompatible);
        assert_eq!(fit(s("16 oz"), s("64 oz")), Fit::Incompatible);
        assert!(Fit::Same < Fit::Close && Fit::Close < Fit::Other && Fit::Other < Fit::Incompatible);
    }

    #[test]
    fn agreeing_sources_raise_each_others_confidence_and_make_no_conflict() {
        let f = reconcile(Kind::Size, &[claim("off", "1.89 L"), claim("kroger", "64 fl oz")]);
        assert!(!f.conflict);
        let shown = f.display.unwrap();
        assert_eq!((shown.source.as_str(), shown.value.as_str()), ("kroger", "64 fl oz"));
        assert!((shown.confidence - 0.95).abs() < 1e-9, "{}", shown.confidence);
        assert!((f.candidates[1].confidence - 0.65).abs() < 1e-9);
    }

    #[test]
    fn disagreeing_sizes_keep_every_value_and_flag_it() {
        let f = reconcile(Kind::Size, &[claim("off", "14.5 oz"), claim("kroger", "32 oz"), claim("fdc", "32.0 ONZ")]);
        assert!(f.conflict);
        // Kroger and FDC agree; they are 0.95 and 0.90, the lone OFF value 0.60.
        assert_eq!(f.display.as_ref().unwrap().source, "kroger");
        let all: Vec<(&str, &str)> = f.candidates.iter().map(|c| (c.source.as_str(), c.value.as_str())).collect();
        assert_eq!(all, vec![("kroger", "32 oz"), ("fdc", "32.0 ONZ"), ("off", "14.5 oz")]);
    }

    #[test]
    fn two_sources_outvote_one_only_when_the_numbers_say_so() {
        // FDC and OFF agree (0.90 and 0.65), Kroger alone says something else (0.90): the tie
        // goes to the higher prior, Kroger.
        let f = reconcile(Kind::Size, &[claim("kroger", "1 lb"), claim("fdc", "32 oz"), claim("off", "32 oz")]);
        assert!(f.conflict);
        assert_eq!(f.display.unwrap().source, "kroger");
        // Without Kroger's claim FDC leads.
        let f = reconcile(Kind::Size, &[claim("off", "14.5 oz"), claim("fdc", "32 oz")]);
        assert_eq!(f.display.unwrap().source, "fdc");
    }

    #[test]
    fn the_display_value_does_not_depend_on_the_order_of_the_claims() {
        let claims = [claim("off", "Oat-Milk"), claim("fdc", "Oatly Oatmilk Original"), claim("kroger", "Oatly Dairy Free Original Oatmilk")];
        let a = reconcile(Kind::Name, &claims);
        let mut rev = claims.to_vec();
        rev.reverse();
        assert_eq!(a, reconcile(Kind::Name, &rev));
        assert_eq!(a.display.unwrap().source, "kroger");
    }

    #[test]
    fn empty_claims_are_unknown_and_a_lone_claim_is_no_conflict() {
        let f = reconcile(Kind::Brand, &[claim("kroger", "  "), claim("off", "Oatly")]);
        assert!(!f.conflict);
        assert_eq!(f.candidates.len(), 1);
        assert_eq!(f.display.unwrap().value, "Oatly");
        let none = reconcile(Kind::Brand, &[]);
        assert_eq!((none.display, none.candidates.len(), none.conflict), (None, 0, false));
    }

    #[test]
    fn brands_agree_by_text_and_names_by_shared_words() {
        assert!(agree(Kind::Brand, "SWANSON", "Swanson"));
        assert!(agree(Kind::Brand, "Campbell Soup Company", "Campbell"));
        assert!(!agree(Kind::Brand, "Kroger", "Simple Truth"));
        assert!(agree(Kind::Name, "Fred Meyer 2% Reduced Fat Milk Gallon", "Reduced fat milk"));
        assert!(!agree(Kind::Name, "Swanson Chicken Broth", "Barilla Spaghetti"));
    }

    #[test]
    fn nutrition_conflicts_ignore_crumbs_and_missing_values() {
        let m = |v: &[(&str, f64)]| v.iter().map(|(k, x)| (k.to_string(), *x)).collect::<std::collections::BTreeMap<_, _>>();
        let a = m(&[("energyKcal", 4.0), ("sodiumMg", 358.0), ("fatG", 0.0), ("fiberG", 1.0)]);
        let b = m(&[("energyKcal", 10.0), ("sodiumMg", 358.0), ("fatG", 0.2), ("proteinG", 3.0)]);
        assert_eq!(nutrition_conflicts(&a, &b), vec!["energyKcal".to_string()]);
    }
}
