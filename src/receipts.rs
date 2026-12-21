//! Receipts: what the household bought, read from a receipt's text or a Kroger purchase-history
//! export, matched to catalog items only when that is certain, and logged as BOUGHT events at the
//! receipt's own time. See `docs/receipts.md` for the why and the decisions.
//!
//! The rules, in one place:
//!   * A line becomes a purchase only on a certain match: a person's earlier confirmation (a
//!     GTIN, a store code or a printed name), a GTIN that exactly one item is linked to, or the
//!     line's name being exactly an item's name (or its plural). Anything else, and any
//!     disagreement between the evidence, waits in the review queue and changes nothing.
//!   * The purchase itself goes through `store::bought_from_receipt`: the same BOUGHT as ticking an
//!     item off, except that a purchase a person already logged within `store::RECEIPT_WINDOW` of
//!     the receipt is the same purchase and is not logged twice.
//!   * A receipt is ingested once: same retailer plus receipt id, or plus identical content, is a
//!     no-op (nothing written, not even a line).
//!   * Quantities and prices are kept for the record (integer cents) but never feed stock: one
//!     receipt, one BOUGHT per item, however many were bought.
//!
//! Like `kroger.rs` and `products.rs`, this module keeps its own SQL.

use std::collections::HashSet;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::products::{self, NoGtin, Normalized, Seen};
use crate::store::{self, ReceiptBuy};
use crate::{names, App};

/// Most item lines one receipt may carry, and the longest text accepted.
pub const MAX_LINES: usize = 400;
pub const MAX_TEXT: usize = 200_000;

// ---------------------------------------------------------------------------
// What was read (pure: no database).
// ---------------------------------------------------------------------------

/// One purchased line as read.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// As printed (or as the export described it).
    pub raw: String,
    /// `raw` without its code, size and quantity.
    pub name: String,
    pub quantity: i32,
    pub size: String,
    /// What was paid for the line, in cents.
    pub price_cents: Option<i64>,
    /// The code as received (a UPC, a Costco item number, a DPCI...).
    pub code: Option<String>,
    /// The code is Kroger's own 13-digit `upc` form (from the Kroger export).
    pub kroger_upc: bool,
}

/// When it was bought: a clock time in the household's zone, or an instant.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Local(NaiveDateTime),
    Utc(DateTime<Utc>),
}

/// One receipt as read. `retailer` and `when` are None when the document did not say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub retailer: Option<String>,
    pub id: Option<String>,
    pub when: Option<When>,
    pub total_cents: Option<i64>,
    pub subtotal_cents: Option<i64>,
    /// Sum of the negative-priced lines (discounts, coupons) that were skipped.
    pub discount_cents: i64,
    /// A store name read off the top of the paper when it is none of the chains we know (a person confirms it).
    pub store_guess: Option<String>,
    pub lines: Vec<Line>,
    /// Lines recognised as not items (tax, tender, savings, fees).
    pub skipped: usize,
}

/// `fred_meyer`, `costco`, `target`, else a snake_case name; None when there is nothing usable.
pub fn retailer_key(s: &str) -> Option<String> {
    let k = names::key(s);
    if k.contains("fred meyer") || k.contains("kroger") {
        return Some("fred_meyer".into());
    }
    if k.contains("costco") {
        return Some("costco".into());
    }
    if k.contains("target") {
        return Some("target".into());
    }
    let snake: String = k.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let snake = snake.split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    (!snake.is_empty() && snake.len() <= 40).then_some(snake)
}

/// "3.49", "$3.49", "1,234.56", "-0.50", "0.50-" as signed cents.
fn price_token(t: &str) -> Option<i64> {
    let (lead, rest) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (trail, rest) = match rest.strip_suffix('-') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let rest = rest.strip_prefix('$').unwrap_or(rest);
    let (whole, frac) = rest.split_once('.')?;
    if frac.len() != 2 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits: String = whole.chars().filter(|c| *c != ',').collect();
    if digits.is_empty() || digits.len() > 7 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let cents = digits.parse::<i64>().ok()? * 100 + frac.parse::<i64>().ok()?;
    Some(if lead || trail { -cents } else { cents })
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A date in a token: 12/14/2026, 12/14/26 or 2026-12-14.
fn date_in(tok: &str) -> Option<NaiveDate> {
    let t = tok.trim_matches(|c: char| !c.is_ascii_digit());
    if let Some((a, rest)) = t.split_once('/') {
        let (b, c) = rest.split_once('/')?;
        let (m, d, y) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?, c.parse::<i32>().ok()?);
        let y = match c.len() {
            2 => 2000 + y,
            4 => y,
            _ => return None,
        };
        return NaiveDate::from_ymd_opt(y, m, d);
    }
    let mut p = t.split('-');
    let (y, m, d) = (p.next()?, p.next()?, p.next()?);
    if p.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}

/// A time in a token: 17:42, 5:42PM, or 5:42 followed by a PM token.
fn time_in(tok: &str, next: Option<&str>) -> Option<NaiveTime> {
    let upper = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_uppercase();
    let (digits, mut pm) = if let Some(r) = upper.strip_suffix("PM") {
        (r, Some(true))
    } else if let Some(r) = upper.strip_suffix("AM") {
        (r, Some(false))
    } else {
        (upper.as_str(), None)
    };
    let mut parts = digits.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: u32 = match parts.next() {
        Some(s) => s.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    if pm.is_none() {
        match next.map(|n| n.trim_matches(|c: char| !c.is_ascii_alphabetic()).to_uppercase()).as_deref() {
            Some("PM") => pm = Some(true),
            Some("AM") => pm = Some(false),
            _ => {}
        }
    }
    let h = match pm {
        Some(is_pm) => {
            if h == 0 || h > 12 {
                return None;
            }
            h % 12 + if is_pm { 12 } else { 0 }
        }
        None => h,
    };
    NaiveTime::from_hms_opt(h, m, s)
}

/// The receipt id after a marker such as "TC#", "Order #" or "Receipt No".
fn id_after(line: &str) -> Option<String> {
    const MARKERS: [&str; 16] = [
        "tc#",
        "tc:",
        "trans#",
        "trans #",
        "trans:",
        "transaction#",
        "transaction #",
        "transaction:",
        "receipt#",
        "receipt #",
        "receipt no",
        "receipt:",
        "order#",
        "order #",
        "order number",
        "ref #",
    ];
    let lower = line.to_lowercase();
    for m in MARKERS {
        let Some(at) = lower.find(m) else { continue };
        let mut id = String::new();
        for tok in lower[at + m.len()..].split_whitespace() {
            let t = tok.trim_matches(|c: char| c == ':' || c == '#' || c == '.');
            if t.is_empty() {
                continue;
            }
            if id.is_empty() {
                if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && t.chars().any(|c| c.is_ascii_digit()) {
                    id.push_str(t);
                } else {
                    break;
                }
            } else if all_digits(t) && all_digits(&id) {
                id.push_str(t); // an id printed in groups of digits: 4821 0093 1177
            } else {
                break;
            }
            if id.len() > 40 {
                break;
            }
        }
        if !id.is_empty() {
            return Some(id.to_uppercase());
        }
    }
    None
}

/// Costco's "Whse: 123 Trn: 456 Reg: 4 Seq: 789" as "123-456-4-789".
fn costco_id(line: &str) -> Option<String> {
    let toks: Vec<String> = line.split_whitespace().map(|t| t.to_lowercase()).collect();
    let mut parts = vec![];
    for (i, t) in toks.iter().enumerate() {
        if ["whse:", "trn:", "reg:", "seq:"].contains(&t.as_str()) {
            if let Some(n) = toks.get(i + 1).filter(|n| all_digits(n)) {
                parts.push(n.clone());
            }
        }
    }
    (parts.len() >= 3).then(|| parts.join("-"))
}

/// Words that begin a line that is not an item (tender, tax, savings...).
const NOISE_START: [&str; 30] = [
    "subtotal",
    "sub total",
    "total",
    "tax",
    "balance",
    "change",
    "cash",
    "visa",
    "mastercard",
    "amex",
    "discover",
    "debit",
    "credit",
    "tender",
    "amount",
    "savings",
    "you saved",
    "coupon",
    "member",
    "payment",
    "approval",
    "items sold",
    "rewards",
    "fuel",
    "discount",
    "tip",
    "gift card",
    "mfr coupon",
    "store coupon",
    "circle",
];
/// Phrases that make a line a fee wherever they appear.
const NOISE_ANYWHERE: &[&str] =
    &["bag fee", "bag charge", "bottle deposit", "crv", "redcard", "debit", "mastercard", "amex", "visa", "change due", "cash tend", "auth code"];

fn words_of(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

fn has_run(words: &[String], phrase: &str, at_start: bool) -> bool {
    let p: Vec<&str> = phrase.split(' ').collect();
    if words.len() < p.len() {
        return false;
    }
    if at_start {
        return words.iter().zip(&p).all(|(a, b)| a == b);
    }
    words.windows(p.len()).any(|w| w.iter().zip(&p).all(|(a, b)| a == b))
}

fn noisy(name: &str) -> bool {
    let w = words_of(name);
    NOISE_START.iter().any(|n| has_run(&w, n, true)) || NOISE_ANYWHERE.iter().any(|n| has_run(&w, n, false))
}

const UNITS: [&str; 22] =
    ["oz", "lb", "lbs", "gal", "ct", "pk", "pack", "l", "ml", "fl", "g", "kg", "qt", "pt", "dz", "doz", "ea", "each", "sht", "sheet", "roll", "rolls"];

/// "64OZ", "12CT", "1.5L" in one token; or a number token followed by a unit token.
fn take_size(tokens: &mut Vec<String>) -> String {
    let is_num = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.') && t.chars().any(|c| c.is_ascii_digit());
    for i in (0..tokens.len()).rev() {
        let t = tokens[i].to_lowercase();
        let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
        let (num, unit) = t.split_at(split);
        if is_num(num) && UNITS.contains(&unit) {
            return tokens.remove(i);
        }
        if is_num(&t) {
            if let Some(next) = tokens.get(i + 1).map(|n| n.to_lowercase()) {
                if UNITS.contains(&next.as_str()) {
                    let unit = tokens.remove(i + 1);
                    let num = tokens.remove(i);
                    return format!("{num} {unit}");
                }
            }
        }
    }
    String::new()
}

/// A name as a lookup key: lowercase words, "2%" kept.
pub fn name_key(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == '%' { c } else { ' ' }).collect();
    names::key(&s)
}

fn dashed_dpci(t: &str) -> bool {
    let p: Vec<&str> = t.split('-').collect();
    p.len() == 3 && [3, 2, 4].iter().zip(&p).all(|(n, s)| s.len() == *n && all_digits(s))
}

fn is_code(t: &str) -> bool {
    (all_digits(t) && (4..=14).contains(&t.len())) || dashed_dpci(t)
}

/// The tail of a printed line: its price and an optional tax flag ("3.49 F", "21.99 A").
fn price_and_rest(tokens: &[&str]) -> Option<(i64, usize)> {
    let n = tokens.len();
    if n >= 2 && tokens[n - 1].len() <= 2 && tokens[n - 1].chars().all(|c| c.is_ascii_alphabetic() || c == '*') {
        if let Some(p) = price_token(tokens[n - 2]) {
            return Some((p, n - 2));
        }
    }
    price_token(tokens.get(n.checked_sub(1)?)?).map(|p| (p, n - 1))
}

/// One printed item line, or None when it is not one (no price, a credit, tender, a fee).
fn item_line(line: &str) -> Option<Result<Line, ()>> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let (price, upto) = price_and_rest(&tokens)?;
    let mut body: Vec<&str> = tokens[..upto].to_vec();
    if body.is_empty() {
        return None;
    }
    if price < 0 || noisy(&body.join(" ")) {
        return Some(Err(()));
    }
    // A leading flag and item number (Costco "E 1850733 ..."), a leading code, or a trailing one.
    let mut code = None;
    if body.len() >= 3 && body[0].len() == 1 && body[0].chars().all(|c| c.is_ascii_alphabetic()) && is_code(body[1]) {
        code = Some(body[1].to_string());
        body.drain(..2);
    } else if body.len() >= 2 && is_code(body[0]) {
        code = Some(body[0].to_string());
        body.remove(0);
    } else if body.len() >= 2 && all_digits(body[body.len() - 1]) && (8..=14).contains(&body[body.len() - 1].len()) {
        code = body.pop().map(str::to_string);
    }
    let mut words: Vec<String> = body.iter().map(|s| s.to_string()).collect();
    let size = take_size(&mut words);
    let name = words.join(" ");
    if name_key(&name).is_empty() {
        return Some(Err(()));
    }
    Some(Ok(Line { raw: line.trim().to_string(), name, quantity: 1, size, price_cents: Some(price), code, kroger_upc: false }))
}

/// "2 @ 3.49", "QTY 2 @ 1.99": a quantity for the item above. "1.62 lb @ 0.59/lb 0.96": a weight.
enum Modifier {
    Quantity(i32),
    Weight { size: String, price: Option<i64> },
}

fn modifier(line: &str) -> Option<Modifier> {
    let mut tokens: Vec<&str> = line.split_whitespace().collect();
    if !tokens.contains(&"@") {
        return None;
    }
    if tokens.first().is_some_and(|t| t.eq_ignore_ascii_case("qty")) {
        tokens.remove(0);
    }
    let first = *tokens.first()?;
    if all_digits(first) {
        return first.parse::<i32>().ok().filter(|q| (1..=99).contains(q)).map(Modifier::Quantity);
    }
    let amount = first.parse::<f64>().ok()?;
    let unit = tokens.get(1)?.to_lowercase();
    if amount <= 0.0 || !UNITS.contains(&unit.as_str()) {
        return None;
    }
    let price = price_and_rest(&tokens).map(|(p, _)| p);
    Some(Modifier::Weight { size: format!("{} {}", first, unit), price })
}

/// OCR often turns 0 into O, 1 into l or I, 5 into S in numbers, glues the tax flag to the price ("3.49F")
/// or writes the decimal point as a comma. Only tokens shaped like a price, date or time are touched, and only
/// when every character could be a digit: names are never rewritten.
fn fix_token(tok: &str) -> String {
    let shaped = tok.chars().any(|c| matches!(c, '.' | ',' | '/' | ':')) && tok.chars().filter(char::is_ascii_digit).count() >= 2;
    let clocky = tok.contains(':') || tok.contains('/');
    if !shaped || !tok.chars().all(|c| c.is_ascii_digit() || "$-.,/:OoIl|SsBb*".contains(c) || (c == '@' && clocky)) {
        return tok.to_string();
    }
    let mut t: String = tok
        .chars()
        .map(|c| match c {
            'O' | 'o' | '@' => '0',
            'I' | 'l' | '|' => '1',
            'S' | 's' => '5',
            'B' | 'b' => '8',
            c => c,
        })
        .collect();
    // 3,49 -> 3.49 (two digits after the last comma, no point anywhere)
    if !t.contains('.') {
        if let Some((a, b)) = t.rsplit_once(',') {
            if b.len() == 2 && b.bytes().all(|x| x.is_ascii_digit()) && !a.is_empty() {
                t = format!("{a}.{b}");
            }
        }
    }
    // 12/14/2626 -> 12/14/2026: a zero read as 6, 8 or 9 inside the year ("20xx" is the only century a till prints now)
    let parts: Vec<&str> = t.split('/').collect();
    if let [m, d, y] = parts[..] {
        let b = y.as_bytes();
        if b.len() == 4 && b[0] == b'2' && matches!(b[1], b'6' | b'8' | b'9') && b[2] == b'2' && m.len() <= 2 && d.len() <= 2 {
            t = format!("{m}/{d}/20{}", &y[2..]);
        }
    }
    t
}

/// Scanner and photo edges put stray marks at the ends of a line ("|     EGGS 3.29 F    !"): drop them, and a lone
/// one-character mark standing apart at the start.
fn clean_edges(line: &str) -> String {
    const JUNK: &str = "|!{}[];\\'`";
    let t = line.trim_matches(|c: char| c.is_whitespace() || JUNK.contains(c));
    // "i     FRED MEYER", "1      i » ee": a single character, a wide gap, then the line
    let mut it = t.char_indices();
    if let (Some((_, c)), Some((i1, _))) = (it.next(), it.next()) {
        let rest = &t[i1..];
        let gap = rest.len() - rest.trim_start().len();
        if gap >= 3
            && (c.is_alphabetic() || c == '1' || c == '\\' || c == '.' || c == ',')
            && !t[..i1].trim().is_empty()
            && rest.trim().chars().any(char::is_alphanumeric)
        {
            return rest.trim().trim_matches(|c: char| JUNK.contains(c) || c.is_whitespace()).to_string();
        }
    }
    t.to_string()
}

/// A line with its numeric-looking tokens repaired and a glued tax flag split off ("3.49F" -> "3.49 F").
fn fix_line(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let cleaned = clean_edges(line);
    for tok in cleaned.split_whitespace() {
        let t = fix_token(tok);
        let split = t.char_indices().last().filter(|(i, c)| *i > 3 && (c.is_ascii_alphabetic() || *c == '*') && price_token(&t[..*i]).is_some());
        match split {
            Some((i, _)) => {
                out.push(t[..i].to_string());
                out.push(t[i..].to_string());
            }
            None => out.push(t),
        }
    }
    out.join(" ")
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

fn month_of(tok: &str) -> Option<u32> {
    let t = tok.trim_matches(|c: char| !c.is_ascii_alphabetic()).to_lowercase();
    if t.len() < 3 || t.len() > 9 {
        return None;
    }
    MONTHS.iter().position(|m| m.starts_with(&t)).map(|i| i as u32 + 1)
}

fn plausible_year(d: &NaiveDate) -> bool {
    let this = Utc::now().date_naive();
    *d >= NaiveDate::from_ymd_opt(2015, 1, 1).expect("date") && *d <= this + Duration::days(366)
}

/// Every date a line says: "12/14/2026", "2026-12-14", "Dec 14, 2026", "14 Dec 2026" (a year is required: never a guess).
fn dates_in_line(toks: &[&str]) -> Vec<NaiveDate> {
    let mut out = vec![];
    let num = |t: &str| t.trim_matches(|c: char| !c.is_ascii_alphanumeric()).parse::<u32>().ok();
    for (i, t) in toks.iter().enumerate() {
        if let Some(d) = date_in(t).filter(plausible_year) {
            out.push(d);
        }
        if let Some(m) = month_of(t) {
            let (a, b) = (toks.get(i + 1).and_then(|x| num(x)), toks.get(i + 2).and_then(|x| num(x)));
            if let (Some(day), Some(y)) = (a, b) {
                let y = if y < 100 { y as i32 + 2000 } else { y as i32 };
                if let Some(d) = NaiveDate::from_ymd_opt(y, m, day).filter(plausible_year) {
                    out.push(d);
                }
            }
            if i > 0 {
                if let (Some(day), Some(y)) = (num(toks[i - 1]), toks.get(i + 1).and_then(|x| num(x))) {
                    let y = if y < 100 { y as i32 + 2000 } else { y as i32 };
                    if let Some(d) = NaiveDate::from_ymd_opt(y, m, day).filter(plausible_year) {
                        out.push(d);
                    }
                }
            }
        }
    }
    out
}

/// Every plausible date the text prints (repaired like a line of a receipt).
pub fn dates_of_text(text: &str) -> Vec<NaiveDate> {
    text.lines()
        .flat_map(|l| dates_in_line(&fix_line(l).split_whitespace().map(str::to_string).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>()))
        .collect()
}

/// Every price token the text prints, in signed cents.
pub fn price_tokens(text: &str) -> Vec<i64> {
    text.lines().flat_map(|l| fix_line(l).split_whitespace().filter_map(price_token).collect::<Vec<_>>()).collect()
}

/// A date printed next to these words is not the purchase date (an offer, a return limit, an expiry).
fn other_date_context(lower: &str) -> bool {
    [
        "exp",
        "valid",
        "thru",
        "through",
        "return by",
        "returns",
        "sell by",
        "use by",
        "best by",
        "offer ends",
        "ends ",
        "good ",
        "until",
        "must be",
        "redeem",
        "by ",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// A line that is only a few words of letters: a brand or a description printed above the item it belongs to.
fn brand_line(l: &str) -> bool {
    let words: Vec<&str> = l.split_whitespace().collect();
    (1..=4).contains(&words.len())
        && l.chars().all(|c| c.is_alphabetic() || c == ' ' || c == '&' || c == '\'' || c == '-')
        && l.chars().filter(|c| c.is_alphabetic()).count() >= 4
}

/// The shop's name from the first lines of the paper: words only (letters, "&", "'", "."), at least two words or six
/// letters, and nothing that reads as a price, a date or the OCR's noise. "Hearth & Crumb Bakery" -> hearth_and_crumb_bakery.
fn store_guess(text: &str) -> Option<String> {
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()).take(3) {
        let l = clean_edges(line);
        let total = l.chars().filter(|c| !c.is_whitespace()).count();
        let letters = l.chars().filter(|c| c.is_alphabetic()).count();
        let words: Vec<&str> = l.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).collect();
        let stray = l.split_whitespace().any(|w| w.chars().count() == 1 && w != "&" && !w.chars().all(char::is_alphabetic));
        let lower = l.to_lowercase();
        if total == 0
            || letters * 100 < total * 85
            || letters < 5
            || stray
            || words.len() > 5
            || ["welcome", "thank", "receipt", "store", "tel", "www"].iter().any(|w| lower.contains(w))
        {
            continue;
        }
        if words.len() < 2 && letters < 6 {
            continue;
        }
        return retailer_key(&l.replace('&', " and ").replace(['\'', '.'], ""));
    }
    None
}

/// A receipt's text, line by line. Reads what is certain and leaves the rest; never guesses a
/// date or an id (a missing one stays None and the caller asks for it).
pub fn parse_text(text: &str) -> Parsed {
    let mut out = Parsed::default();
    // Date and time candidates (line number, value, other-purpose context, line has a time). The purchase date is the
    // first one not printed next to an expiry, offer or return limit, preferring a line that also has a time.
    let mut dates: Vec<(usize, NaiveDate, bool, bool)> = vec![];
    let mut times: Vec<(usize, NaiveTime, bool)> = vec![];
    // A name printed on a line of its own, waiting for the weight line under it.
    let mut name_only: Option<String> = None;
    for (n, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        let fixed = fix_line(line);
        let line = fixed.as_str();
        let upper = line.to_uppercase();
        if n < 12 && out.retailer.is_none() {
            out.retailer = ["FRED MEYER", "KROGER", "COSTCO", "TARGET"].iter().find(|k| upper.contains(*k)).and_then(|k| retailer_key(k));
        }
        if out.id.is_none() {
            out.id = costco_id(line).or_else(|| id_after(line));
        }
        let toks: Vec<&str> = line.split_whitespace().collect();
        let other = other_date_context(&line.to_lowercase());
        let on_line = dates_in_line(&toks);
        let mut line_time = None;
        for (i, t) in toks.iter().enumerate() {
            if line_time.is_none() && t.contains(':') {
                line_time = time_in(t, toks.get(i + 1).copied());
            }
        }
        for d in on_line {
            dates.push((n, d, other, line_time.is_some()));
        }
        if let Some(t) = line_time {
            times.push((n, t, other));
        }
        match modifier(line) {
            Some(Modifier::Quantity(q)) => {
                if let Some(last) = out.lines.last_mut() {
                    last.quantity = q;
                }
                continue;
            }
            Some(Modifier::Weight { size, price }) => {
                match (name_only.take(), price) {
                    (Some(name), Some(p)) => {
                        out.lines.push(Line { raw: format!("{name} {size}"), name, quantity: 1, size, price_cents: Some(p), code: None, kroger_upc: false })
                    }
                    _ => {
                        if let Some(last) = out.lines.last_mut() {
                            last.size = size;
                        }
                    }
                }
                continue;
            }
            None => {}
        }
        let first = words_of(line);
        if (first.first().map(String::as_str) == Some("total") && first.len() <= 2 && first.get(1).map(String::as_str) != Some("savings"))
            || has_run(&first, "balance due", true)
            || has_run(&first, "amount due", true)
        {
            if let Some((p, _)) = price_and_rest(&toks) {
                out.total_cents = Some(p);
            }
            out.skipped += 1;
            name_only = None;
            continue;
        }
        if first.first().map(String::as_str) == Some("subtotal") || has_run(&first, "sub total", true) {
            if let Some((p, _)) = price_and_rest(&toks) {
                out.subtotal_cents = Some(p);
            }
            out.skipped += 1;
            name_only = None;
            continue;
        }
        match item_line(line) {
            Some(Ok(mut l)) => {
                // A brand or description on the line above ("ORGANIC VALLEY" over "WHOLE MILK 1 GAL"), once the header (an id or a date) is behind us.
                if let Some(above) = name_only.take().filter(|a| (out.id.is_some() || !dates.is_empty()) && brand_line(a)) {
                    l.name = format!("{above} {}", l.name);
                    l.raw = format!("{above} {}", l.raw);
                }
                out.lines.push(l);
                name_only = None;
            }
            Some(Err(())) => {
                out.skipped += 1;
                if let Some((p, _)) = price_and_rest(&toks).filter(|(p, _)| *p < 0) {
                    out.discount_cents += -p;
                }
                name_only = None;
            }
            None => {
                name_only = (name_key(line).len() >= 3 && !noisy(line)).then(|| line.to_string());
            }
        }
    }
    if out.retailer.is_none() {
        out.store_guess = store_guess(text);
    }
    let chosen = dates.iter().find(|(_, _, other, has_time)| !other && *has_time).or_else(|| dates.iter().find(|(_, _, other, _)| !other));
    let time = chosen.and_then(|(n, ..)| times.iter().find(|(tn, ..)| tn == n)).or_else(|| times.iter().find(|(_, _, other)| !other)).map(|t| t.1);
    out.when = chosen.map(|(_, d, ..)| When::Local(d.and_time(time.unwrap_or_else(|| NaiveTime::from_hms_opt(12, 0, 0).expect("noon")))));
    out
}

fn field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(*k).filter(|x| !x.is_null()))
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Dollars (a number or a string) as cents; an object is read as Kroger prices are:
/// what was paid, else the promo price, else the regular one.
fn cents_from(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| (f * 100.0).round() as i64),
        Value::String(s) => price_token(s.trim()).or_else(|| s.trim().parse::<f64>().ok().map(|f| (f * 100.0).round() as i64)),
        Value::Object(_) => {
            let paid = field(v, &["paid", "extended", "total"]).and_then(cents_from);
            let promo = field(v, &["promo"]).and_then(cents_from).filter(|p| *p > 0);
            paid.or(promo).or_else(|| field(v, &["regular"]).and_then(cents_from))
        }
        _ => None,
    }
}

/// An instant ("2026-12-15T18:12:00-08:00"), a household-local time without an offset, or a day.
pub fn when_from_str(s: &str) -> Option<When> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(When::Utc(t.with_timezone(&Utc)));
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Some(When::Local(t));
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| When::Local(d.and_time(NaiveTime::from_hms_opt(12, 0, 0).expect("noon"))))
}

/// A Kroger purchase-history export: one receipt, an array of them, or either wrapped in
/// `{"data": ...}`. The envelope is ASSUMED from the Kroger API's conventions (see docs/receipts.md,
/// V10): every field is looked up under the likely names, and what is missing stays missing.
pub fn parse_kroger(v: &Value) -> Vec<Parsed> {
    fn receipts_in(v: &Value) -> Vec<&Value> {
        match v {
            Value::Array(a) => a.iter().collect(),
            Value::Object(o) => match o.get("data").or_else(|| o.get("receipts")).or_else(|| o.get("purchases")) {
                Some(inner) => receipts_in(inner),
                None => vec![v],
            },
            _ => vec![],
        }
    }
    receipts_in(v)
        .into_iter()
        .filter(|r| r.is_object())
        .map(|r| {
            let mut p = Parsed {
                retailer: Some("fred_meyer".into()),
                id: field(r, &["receiptId", "transactionId", "receiptNumber", "id"]).and_then(text_of),
                when: field(r, &["transactionTime", "transactionDate", "purchaseDate", "purchasedAt", "date"])
                    .and_then(text_of)
                    .and_then(|s| when_from_str(&s)),
                total_cents: field(r, &["total", "totalPaid", "orderTotal"]).and_then(cents_from),
                ..Parsed::default()
            };
            if let Some(chain) = r.get("location").and_then(|l| field(l, &["chain", "name"])).and_then(text_of).and_then(|c| retailer_key(&c)) {
                p.retailer = Some(chain);
            }
            let items = field(r, &["items", "lineItems", "products"]).and_then(Value::as_array).cloned().unwrap_or_default();
            for it in &items {
                let desc = field(it, &["description", "name", "productName"]).and_then(text_of).unwrap_or_default();
                let quantity = field(it, &["quantity", "qty"])
                    .and_then(Value::as_f64)
                    .filter(|q| q.fract() == 0.0)
                    .map(|q| q as i64)
                    .filter(|q| (1..=99).contains(q))
                    .unwrap_or(1) as i32;
                let price = field(it, &["paidPrice", "extendedPrice", "totalPrice", "total", "amount", "price"]).and_then(cents_from);
                if desc.is_empty() || price.is_none() || price.is_some_and(|p| p < 0) || noisy(&desc) || name_key(&desc).is_empty() {
                    p.skipped += 1;
                    continue;
                }
                let code = field(it, &["upc", "productId", "gtin", "upcCode"]).and_then(text_of);
                p.lines.push(Line {
                    raw: desc.clone(),
                    name: desc,
                    quantity,
                    size: field(it, &["size", "packageSize"]).and_then(text_of).unwrap_or_default(),
                    price_cents: price,
                    kroger_upc: code.as_deref().is_some_and(|c| c.len() == 13),
                    code,
                });
            }
            p
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Matching a line to an item (pure parts).
// ---------------------------------------------------------------------------

/// The products source a line's code belongs to, and what it normalizes to.
pub fn code_of(retailer: &str, line: &Line) -> Option<(products::Source, String, Normalized)> {
    use products::Source;
    let raw = line.code.as_deref()?.trim().to_string();
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    let source = if line.kroger_upc {
        Source::KrogerUpc13
    } else {
        match retailer {
            "costco" => Source::CostcoItem,
            "target" if matches!(products::target_dpci(&raw), Err(NoGtin::StoreId)) => Source::TargetDpci,
            _ => Source::ReceiptCode,
        }
    };
    let norm = products::normalize(source, &raw);
    Some((source, raw, norm))
}

/// Catalog items a line might mean, for a person to choose from: every item all of whose words
/// are in the line (plural or not), most words first. A suggestion only; it decides nothing.
pub fn suggest(key: &str, items: &[(Uuid, String, String)]) -> Vec<Uuid> {
    let line_words: Vec<&str> = key.split(' ').collect();
    let has = |w: &str| names::variants(w).iter().any(|v| line_words.contains(&v.as_str()));
    let mut found: Vec<(usize, &str, Uuid)> =
        items.iter().filter(|(_, _, k)| !k.is_empty() && k.split(' ').all(has)).map(|(id, name, k)| (k.split(' ').count(), name.as_str(), *id)).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    found.into_iter().take(5).map(|f| f.2).collect()
}

/// What to do with a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Certain: this item, and how we know.
    Item(Uuid, &'static str),
    /// A person said this is not a household item.
    Ignore,
    /// Not certain: a person decides (these are only suggestions).
    Ask(Vec<Uuid>),
}

/// Combines the evidence. `by_gtin` are the items linked to the line's GTIN; `by_name` the item
/// the name exactly is. Two different answers, or a GTIN shared by several items, is a question.
pub fn combine(by_gtin: &[Uuid], by_name: Option<Uuid>, suggestions: Vec<Uuid>) -> Decision {
    match (by_gtin, by_name) {
        ([one], None) => Decision::Item(*one, "gtin"),
        ([one], Some(n)) if *one == n => Decision::Item(*one, "gtin"),
        ([one], Some(n)) => Decision::Ask(vec![*one, n]),
        ([], Some(n)) => Decision::Item(n, "name"),
        ([], None) => Decision::Ask(suggestions),
        (many, _) => {
            let mut all = many.to_vec();
            all.extend(by_name.filter(|n| !many.contains(n)));
            Decision::Ask(all)
        }
    }
}

// ---------------------------------------------------------------------------
// Ingesting (database).
// ---------------------------------------------------------------------------

/// What `POST /api/v1/receipts` was given.
pub struct Ingest<'a> {
    pub retailer: Option<&'a str>,
    pub text: Option<&'a str>,
    pub json: Option<&'a Value>,
    pub purchased_at: Option<&'a str>,
    pub who: &'a str,
    /// IANA zone for a receipt time with no offset.
    pub tz: &'a str,
}

pub(crate) struct Prepared {
    pub(crate) line: Line,
    pub(crate) key: String,
    pub(crate) code: Option<(products::Source, String, Normalized)>,
}

impl Prepared {
    pub(crate) fn new(retailer: &str, line: Line) -> Prepared {
        Prepared { key: name_key(&line.name), code: code_of(retailer, &line), line }
    }
    pub(crate) fn gtin(&self) -> Option<String> {
        self.code.as_ref().and_then(|(_, _, n)| n.as_ref().ok().cloned())
    }
    fn code_key(&self) -> Option<String> {
        self.code.as_ref().map(|(s, raw, _)| format!("{}:{raw}", s.as_str()))
    }
}

pub(crate) type ItemRow = (Uuid, String, String);

/// The list a retailer's purchases are put down to (events carry it), if the household has one.
async fn list_for(tx: &mut PgConnection, retailer: &str) -> AppResult<Option<Uuid>> {
    let mut names: Vec<String> = vec![retailer.replace('_', " ")];
    if retailer == "fred_meyer" {
        names.extend(["fred meyers".into(), "kroger".into()]);
    }
    Ok(sqlx::query_scalar("SELECT id FROM lists WHERE lower(name) = ANY($1) ORDER BY position LIMIT 1").bind(names).fetch_optional(tx).await?)
}

/// One BOUGHT for an item per receipt, however many lines say so.
async fn buy(tx: &mut PgConnection, receipt_id: Uuid, at: DateTime<Utc>, list: Option<Uuid>, item: Uuid) -> AppResult<(&'static str, i64, Option<Uuid>)> {
    let same: Option<i64> = sqlx::query_scalar(
        "SELECT event_id FROM receipt_lines WHERE receipt_id = $1 AND item_id = $2 AND status IN ('bought', 'covered') AND event_id IS NOT NULL LIMIT 1",
    )
    .bind(receipt_id)
    .bind(item)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(ev) = same {
        return Ok(("covered", ev, None));
    }
    Ok(match store::bought_from_receipt(tx, item, at, list).await? {
        ReceiptBuy::Recorded(id, entry) => ("bought", id, entry),
        ReceiptBuy::Covered(id) => ("covered", id, None),
    })
}

/// A person's earlier answer for any of the line's keys (GTIN first, then code, then name).
async fn alias(tx: &mut PgConnection, retailer: &str, p: &Prepared) -> AppResult<Option<Option<Uuid>>> {
    let rows: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT kind, item_id FROM receipt_aliases
          WHERE (kind = 'gtin' AND key = $1) OR (kind = 'code' AND key = $2) OR (kind = 'name' AND key = $3)",
    )
    .bind(p.gtin())
    .bind(p.code_key())
    .bind(format!("{retailer}:{}", p.key))
    .fetch_all(tx)
    .await?;
    Ok(["gtin", "code", "name"].iter().find_map(|k| rows.iter().find(|(kind, _)| kind == k).map(|(_, item)| *item)))
}

pub(crate) async fn decide(tx: &mut PgConnection, retailer: &str, p: &Prepared, items: &[ItemRow]) -> AppResult<Decision> {
    match alias(tx, retailer, p).await? {
        Some(None) => return Ok(Decision::Ignore),
        Some(Some(item)) => return Ok(Decision::Item(item, "alias")),
        None => {}
    }
    let by_gtin: Vec<Uuid> = match p.gtin() {
        Some(g) => sqlx::query_scalar("SELECT DISTINCT item_id FROM item_products WHERE gtin14 = $1 ORDER BY item_id").bind(g).fetch_all(&mut *tx).await?,
        None => vec![],
    };
    let by_name = names::variants(&p.key).iter().find_map(|k| items.iter().find(|i| i.2 == *k)).map(|i| i.0);
    Ok(combine(&by_gtin, by_name, suggest(&p.key, items)))
}

pub(crate) async fn all_items(tx: &mut PgConnection) -> AppResult<Vec<ItemRow>> {
    Ok(sqlx::query_as("SELECT id, name, name_key FROM items").fetch_all(tx).await?)
}

/// Read a receipt (text or Kroger JSON) and ingest each receipt in it, each in its own transaction.
pub async fn ingest(db: &PgPool, req: Ingest<'_>) -> AppResult<Value> {
    let (format, parsed) = match (req.text, req.json) {
        (Some(_), Some(_)) => return Err(AppError::BadRequest("send text or json, not both")),
        (None, None) => return Err(AppError::BadRequest("text or json is required")),
        (Some(t), None) => {
            if t.chars().count() > MAX_TEXT {
                return Err(AppError::Invalid("receipt text is too long"));
            }
            ("text", vec![parse_text(t)])
        }
        (None, Some(j)) => ("kroger_json", parse_kroger(j)),
    };
    if parsed.is_empty() {
        return Err(AppError::Invalid("no receipt found in that"));
    }
    let retailer = match req.retailer.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => Some(retailer_key(r).ok_or(AppError::Invalid("retailer needs a name"))?),
        None => None,
    };
    let when = match req.purchased_at.map(str::trim).filter(|r| !r.is_empty()) {
        Some(s) => Some(when_from_str(s).ok_or(AppError::Invalid("purchasedAt must be a date (2026-12-14) or a time (2026-12-14T17:42:00-08:00)"))?),
        None => None,
    };
    if when.is_some() && parsed.len() > 1 {
        return Err(AppError::Invalid("purchasedAt can only go with one receipt: it would date every receipt in the file the same"));
    }
    let mut reports = vec![];
    for p in parsed {
        let retailer = retailer.clone().or(p.retailer.clone()).ok_or(AppError::Invalid("couldn't tell the store: send retailer"))?;
        let when = when.clone().or(p.when.clone()).ok_or(AppError::Invalid("couldn't find the date: send purchasedAt"))?;
        if p.lines.is_empty() {
            return Err(AppError::Invalid("no item lines found"));
        }
        if p.lines.len() > MAX_LINES {
            return Err(AppError::Invalid("too many lines in one receipt"));
        }
        reports.push(ingest_one(db, &retailer, format, when, p, req.who, req.tz, &[], None).await?);
    }
    let sum = |k: &str| reports.iter().map(|r| r["counts"][k].as_i64().unwrap_or(0)).sum::<i64>();
    let counts = json!({ "lines": sum("lines"), "bought": sum("bought"), "covered": sum("covered"), "pending": sum("pending"), "ignored": sum("ignored") });
    let duplicate = reports.iter().all(|r| r["duplicate"] == true);
    Ok(json!({ "duplicate": duplicate, "counts": counts, "receipts": reports }))
}

/// What a person decided for a line before the receipt was written (the photo review's confirm).
#[derive(Clone, Debug)]
pub struct Forced {
    pub pick: Pick,
    pub remember: bool,
}

#[derive(Clone, Debug)]
pub enum Pick {
    Item(Uuid),
    /// An item for this name: the existing one, else a new one.
    New(String),
    Ignore,
}

/// Receipts are written one at a time: the id/no-id duplicate check, the "same trip from another source" window and
/// the per-item purchase check then never race each other (a household makes a few receipts a week).
async fn receipt_turn(tx: &mut PgConnection) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(7331001)").execute(tx).await?;
    Ok(())
}

/// A person's "remember this" for a printed line: its GTIN, code and printed name now mean `item` (None: not an item).
/// An alias that is new is owned by `receipt` (undoing the receipt removes it); one that already existed keeps its owner.
#[allow(clippy::too_many_arguments)]
async fn remember_line(
    tx: &mut PgConnection,
    receipt: Uuid,
    retailer: &str,
    key: &str,
    gtin: Option<String>,
    code_key: Option<String>,
    item: Option<Uuid>,
    who: &str,
) -> AppResult<()> {
    for (kind, k) in [("gtin", gtin), ("code", code_key), ("name", (!key.is_empty()).then(|| format!("{retailer}:{key}")))] {
        let Some(k) = k else { continue };
        let made = sqlx::query(
            "INSERT INTO receipt_aliases (kind, key, item_id, confirmed_by, receipt_id) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (kind, key) DO NOTHING",
        )
        .bind(kind)
        .bind(&k)
        .bind(item)
        .bind(who)
        .bind(receipt)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if made == 0 {
            sqlx::query("UPDATE receipt_aliases SET item_id = $3, confirmed_by = $4, confirmed_at = now() WHERE kind = $1 AND key = $2")
                .bind(kind)
                .bind(&k)
                .bind(item)
                .bind(who)
                .execute(&mut *tx)
                .await?;
        }
    }
    Ok(())
}

/// What a line cost, per item, store and day (price history). The same price on the same day is one row.
async fn note_price(tx: &mut PgConnection, receipt: Uuid, retailer: &str, day: &str, item: Uuid, gtin: Option<&str>, line: &Line) -> AppResult<()> {
    let Some(cents) = line.price_cents.filter(|c| *c > 0 && *c <= 10_000_000) else { return Ok(()) };
    sqlx::query(
        "INSERT INTO price_observations (item_id, gtin14, retailer, day, cents, quantity, size, receipt_id)
         VALUES ($1, $2, $3, $4::date, $5, $6, $7, $8) ON CONFLICT (item_id, retailer, day, cents) DO NOTHING",
    )
    .bind(item)
    .bind(gtin)
    .bind(retailer)
    .bind(day)
    .bind(cents as i32)
    .bind(line.quantity.clamp(1, 999))
    .bind(&line.size)
    .bind(receipt)
    .execute(tx)
    .await?;
    Ok(())
}

/// The photo this receipt came from is done with, in the receipt's own transaction: never one without the other. The raw
/// OCR text goes, the proposal stays (undo needs it). The caller deletes the photo; while `image_path` is set the sweep still can.
async fn scan_confirmed(tx: &mut PgConnection, scan: Uuid, receipt: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE receipt_scans SET state = 'confirmed', receipt_id = $2, ocr_text = NULL, updated_at = now() WHERE id = $1")
        .bind(scan)
        .bind(receipt)
        .execute(tx)
        .await?;
    Ok(())
}

/// Log one receipt. `scan` is the photo a person confirmed it from: one photo is one receipt, whoever confirms it first.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ingest_one(
    db: &PgPool,
    retailer: &str,
    format: &str,
    when: When,
    p: Parsed,
    who: &str,
    tz: &str,
    forced: &[Option<Forced>],
    scan: Option<Uuid>,
) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    receipt_turn(&mut tx).await?;
    if let Some(scan) = scan {
        // Asked again now that it is our turn: another phone may have confirmed or discarded this photo while we waited.
        let now: Option<(String, Option<Uuid>)> =
            sqlx::query_as("SELECT state, receipt_id FROM receipt_scans WHERE id = $1 FOR UPDATE").bind(scan).fetch_optional(&mut *tx).await?;
        match now {
            Some((state, _)) if state == "ready" => {}
            Some((state, Some(done))) if state == "confirmed" => return report(&mut tx, done, true, 0).await,
            _ => return Err(AppError::Conflict("that scan was discarded")),
        }
    }
    let (at, day): (DateTime<Utc>, String) = match &when {
        // The household's day, not the UTC one: an evening trip is already tomorrow in UTC, and its paper receipt says today.
        When::Utc(t) => (*t, sqlx::query_scalar("SELECT to_char($1 AT TIME ZONE $2, 'YYYY-MM-DD')").bind(*t).bind(tz).fetch_one(&mut *tx).await?),
        When::Local(n) => (sqlx::query_scalar("SELECT ($1::timestamp AT TIME ZONE $2)").bind(*n).bind(tz).fetch_one(&mut *tx).await?, n.date().to_string()),
    };
    if at > Utc::now() + Duration::days(1) {
        return Err(AppError::Invalid("that receipt is dated in the future"));
    }
    let prepared: Vec<Prepared> = p.lines.iter().map(|l| Prepared { key: name_key(&l.name), code: code_of(retailer, l), line: l.clone() }).collect();
    let canonical = format!(
        "{retailer}|{day}|{}",
        prepared
            .iter()
            .map(|x| format!("{}|{}|{}|{}", x.key, x.line.price_cents.unwrap_or(-1), x.line.quantity, x.line.code.as_deref().unwrap_or("")))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let hash: String = sqlx::query_scalar("SELECT encode(sha256(convert_to($1, 'UTF8')), 'hex')").bind(canonical).fetch_one(&mut *tx).await?;
    let key = p.id.clone().filter(|i| i.len() <= 70).unwrap_or_else(|| format!("h:{}", &hash[..32]));
    // Seen before? By its own id, or by its content when either copy has no id (a retyped or
    // photographed copy). Two receipts that both carry an id and differ are two receipts, even
    // if they list the same things.
    let has_id = p.id.as_ref().is_some_and(|i| i.len() <= 70);
    let known: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM receipts WHERE retailer = $1
            AND (receipt_key = $2 OR (content_hash = $3 AND ($4 = false OR receipt_key LIKE 'h:%')))
          ORDER BY ingested_at LIMIT 1",
    )
    .bind(retailer)
    .bind(&key)
    .bind(&hash)
    .bind(has_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(known) = known {
        let out = report(&mut tx, known, true, 0).await?;
        if let Some(scan) = scan {
            scan_confirmed(&mut tx, scan, known).await?;
            tx.commit().await?;
        }
        return Ok(out);
    }
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO receipts (retailer, receipt_key, content_hash, format, purchased_at, total_cents, ingested_by, day)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::date) ON CONFLICT (retailer, receipt_key) DO NOTHING RETURNING id",
    )
    .bind(retailer)
    .bind(&key)
    .bind(&hash)
    .bind(format)
    .bind(at)
    .bind(p.total_cents.and_then(|c| i32::try_from(c).ok()))
    .bind(who)
    .bind(&day)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = id else {
        // A twin got in first (two posts at once): this one is the duplicate. Nothing is written.
        let known: Uuid =
            sqlx::query_scalar("SELECT id FROM receipts WHERE retailer = $1 AND receipt_key = $2").bind(retailer).bind(&key).fetch_one(&mut *tx).await?;
        return report(&mut tx, known, true, 0).await;
    };

    let items = all_items(&mut tx).await?;
    let list = list_for(&mut tx, retailer).await?;
    for (n, x) in prepared.iter().enumerate() {
        let force = forced.get(n).and_then(Option::as_ref);
        let decision = match force.map(|f| &f.pick) {
            Some(Pick::Item(i)) => Decision::Item(*i, "person"),
            Some(Pick::New(name)) => Decision::Item(store::item_for_receipt(&mut tx, name).await?.0, "person"),
            Some(Pick::Ignore) => Decision::Ignore,
            None => decide(&mut tx, retailer, x, &items).await?,
        };
        #[allow(clippy::type_complexity)]
        let (status, item, how, event, candidates, entry): (&str, Option<Uuid>, Option<&str>, Option<i64>, Vec<Uuid>, Option<Uuid>) = match decision {
            Decision::Item(item, how) => {
                let (status, ev, entry) = buy(&mut tx, id, at, list, item).await?;
                (status, Some(item), Some(how), Some(ev), vec![], entry)
            }
            Decision::Ignore => ("ignored", None, Some(if force.is_some() { "person" } else { "alias" }), None, vec![], None),
            Decision::Ask(c) => ("pending", None, None, None, c, None),
        };
        if let Some(item) = item {
            note_price(&mut tx, id, retailer, &day, item, x.gtin().as_deref(), &x.line).await?;
        }
        if force.is_some_and(|f| f.remember) {
            remember_line(&mut tx, id, retailer, &x.key, x.gtin(), x.code_key(), item, who).await?;
        }
        let (source, raw_code) = match &x.code {
            Some((s, raw, _)) => (Some(s.as_str()), Some(raw.as_str())),
            None => (None, None),
        };
        sqlx::query(
            "INSERT INTO receipt_lines (receipt_id, line_no, raw, name, key, quantity, size, price_cents, raw_code, code_source, gtin14,
                                        item_id, match_how, status, candidates, event_id, resolved_at, resolved_by, entry_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, CASE WHEN $14 = 'pending' THEN NULL ELSE now() END, $17, $18)",
        )
        .bind(id)
        .bind(n as i32 + 1)
        .bind(&x.line.raw)
        .bind(&x.line.name)
        .bind(&x.key)
        .bind(x.line.quantity)
        .bind(&x.line.size)
        .bind(x.line.price_cents.and_then(|c| i32::try_from(c).ok()))
        .bind(raw_code)
        .bind(source)
        .bind(x.gtin())
        .bind(item)
        .bind(how)
        .bind(status)
        .bind(&candidates)
        .bind(event)
        .bind(if status == "pending" { "" } else { who })
        .bind(entry)
        .execute(&mut *tx)
        .await?;
    }
    let out = report(&mut tx, id, false, p.skipped).await?;
    if let Some(scan) = scan {
        scan_confirmed(&mut tx, scan, id).await?;
    }
    tx.commit().await?;

    // What the codes were (best effort, as Kroger's hook: never fails the receipt).
    let seen: Vec<Seen> = prepared
        .iter()
        .filter_map(|x| x.code.as_ref())
        .map(|(source, raw, norm)| Seen { source: *source, raw_id: raw.clone(), norm: norm.clone(), at })
        .collect();
    if !seen.is_empty() {
        if let Err(e) = products::register(db, &[], &seen).await {
            eprintln!("receipts: couldn't register product ids: {e}");
        }
    }
    Ok(out)
}

#[derive(sqlx::FromRow)]
struct LineRow {
    id: Uuid,
    line_no: i32,
    raw: String,
    name: String,
    quantity: i32,
    size: String,
    price_cents: Option<i32>,
    status: String,
    match_how: Option<String>,
    item_id: Option<Uuid>,
    item: Option<String>,
    candidates: Vec<Uuid>,
}

/// A receipt and its lines as the API shows them.
async fn report(tx: &mut PgConnection, id: Uuid, duplicate: bool, skipped: usize) -> AppResult<Value> {
    let head: (String, DateTime<Utc>, String, Option<i32>) = sqlx::query_as("SELECT retailer, purchased_at, format, total_cents FROM receipts WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("no such receipt"))?;
    let lines: Vec<LineRow> = sqlx::query_as(
        "SELECT l.id, l.line_no, l.raw, l.name, l.quantity, l.size, l.price_cents, l.status, l.match_how, l.item_id, i.name AS item, l.candidates
           FROM receipt_lines l LEFT JOIN items i ON i.id = l.item_id WHERE l.receipt_id = $1 ORDER BY l.line_no",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let count = |s: &str| lines.iter().filter(|l| l.status == s).count();
    Ok(json!({
        "id": id, "retailer": head.0, "purchasedAt": head.1, "format": head.2, "totalCents": head.3,
        "duplicate": duplicate, "skipped": skipped,
        "counts": { "lines": lines.len(), "bought": count("bought"), "covered": count("covered"), "pending": count("pending"), "ignored": count("ignored") },
        "lines": lines.iter().map(|l| json!({
            "id": l.id, "lineNo": l.line_no, "raw": l.raw, "name": l.name, "quantity": l.quantity, "size": l.size,
            "priceCents": l.price_cents, "status": l.status, "how": l.match_how,
            "item": l.item_id.map(|i| json!({ "id": i, "name": l.item })), "candidateIds": l.candidates,
        })).collect::<Vec<_>>(),
    }))
}

// ---------------------------------------------------------------------------
// The review queue.
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct PendingRow {
    id: Uuid,
    receipt_id: Uuid,
    retailer: String,
    purchased_at: DateTime<Utc>,
    name: String,
    raw: String,
    quantity: i32,
    size: String,
    price_cents: Option<i32>,
    candidates: Vec<Uuid>,
}

/// Everything waiting for a person, newest receipt first.
pub async fn review(db: &PgPool) -> AppResult<Value> {
    let rows: Vec<PendingRow> = sqlx::query_as(
        "SELECT l.id, r.id AS receipt_id, r.retailer, r.purchased_at, l.name, l.raw, l.quantity, l.size, l.price_cents, l.candidates
           FROM receipt_lines l JOIN receipts r ON r.id = l.receipt_id
          WHERE l.status = 'pending' ORDER BY r.purchased_at DESC, l.line_no LIMIT 200",
    )
    .fetch_all(db)
    .await?;
    let wanted: Vec<Uuid> = rows.iter().flat_map(|r| r.candidates.iter().copied()).collect::<HashSet<_>>().into_iter().collect();
    let named: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM items WHERE id = ANY($1)").bind(&wanted).fetch_all(db).await?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM receipt_lines WHERE status = 'pending'").fetch_one(db).await?;
    let lines: Vec<Value> = rows
        .iter()
        .map(|r| {
            let candidates: Vec<Value> =
                r.candidates.iter().filter_map(|c| named.iter().find(|(id, _)| id == c).map(|(id, name)| json!({ "id": id, "name": name }))).collect();
            json!({
                "id": r.id, "receiptId": r.receipt_id, "retailer": r.retailer, "purchasedAt": r.purchased_at,
                "name": r.name, "raw": r.raw, "quantity": r.quantity, "size": r.size, "priceCents": r.price_cents,
                "candidates": candidates,
            })
        })
        .collect();
    Ok(json!({ "total": total, "lines": lines }))
}

#[derive(sqlx::FromRow)]
struct Waiting {
    id: Uuid,
    receipt_id: Uuid,
    retailer: String,
    purchased_at: DateTime<Utc>,
    key: String,
    raw_code: Option<String>,
    code_source: Option<String>,
    gtin14: Option<String>,
    status: String,
    price_cents: Option<i32>,
    quantity: i32,
    size: String,
    name: String,
}

impl Waiting {
    fn code_key(&self) -> Option<String> {
        Some(format!("{}:{}", self.code_source.as_ref()?, self.raw_code.as_ref()?))
    }
}

/// What a person decided for one line.
pub enum Answer {
    Item(Uuid),
    Ignore,
}

/// A person confirms a line (or ignores it). Nothing happens to a line that was already settled.
/// With `remember`, the line's GTIN, code and name are remembered for this answer and every other
/// waiting line with the same ones is settled the same way.
pub async fn answer(db: &PgPool, line_id: Uuid, answer: Answer, remember: bool, who: &str) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    receipt_turn(&mut tx).await?;
    let line: Waiting = sqlx::query_as(
        "SELECT l.id, l.receipt_id, r.retailer, r.purchased_at, l.key, l.raw_code, l.code_source, l.gtin14, l.status, l.price_cents, l.quantity, l.size, l.name
           FROM receipt_lines l JOIN receipts r ON r.id = l.receipt_id WHERE l.id = $1 FOR UPDATE OF l",
    )
    .bind(line_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("no such receipt line"))?;
    if line.status != "pending" {
        return Ok(json!({ "changed": false, "status": line.status, "alsoSettled": 0 }));
    }
    if let Answer::Item(item) = &answer {
        let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM items WHERE id = $1)").bind(item).fetch_one(&mut *tx).await?;
        if !known {
            return Err(AppError::NotFound("no such item"));
        }
    }
    let item = match &answer {
        Answer::Item(i) => Some(*i),
        Answer::Ignore => None,
    };
    settle(&mut tx, &line, item, "person", who).await?;
    let mut also = 0;
    if remember {
        remember_line(&mut tx, line.receipt_id, &line.retailer, &line.key, line.gtin14.clone(), line.code_key(), item, who).await?;
        let others: Vec<Waiting> = sqlx::query_as(
            "SELECT l.id, l.receipt_id, r.retailer, r.purchased_at, l.key, l.raw_code, l.code_source, l.gtin14, l.status, l.price_cents, l.quantity, l.size, l.name
               FROM receipt_lines l JOIN receipts r ON r.id = l.receipt_id
              WHERE l.status = 'pending' AND l.id <> $1
                AND (($2::text IS NOT NULL AND l.gtin14 = $2)
                  OR ($3::text IS NOT NULL AND l.code_source || ':' || l.raw_code = $3)
                  OR (r.retailer = $4 AND l.key = $5))
              ORDER BY r.purchased_at, l.line_no FOR UPDATE OF l",
        )
        .bind(line.id)
        .bind(&line.gtin14)
        .bind(line.code_key())
        .bind(&line.retailer)
        .bind(&line.key)
        .fetch_all(&mut *tx)
        .await?;
        for o in &others {
            settle(&mut tx, o, item, "alias", who).await?;
            also += 1;
        }
    }
    let status: String = sqlx::query_scalar("SELECT status FROM receipt_lines WHERE id = $1").bind(line_id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({ "changed": true, "status": status, "alsoSettled": also }))
}

/// Settle one waiting line: a purchase for `item`, or ignored when there is none.
async fn settle(tx: &mut PgConnection, line: &Waiting, item: Option<Uuid>, how: &str, who: &str) -> AppResult<()> {
    let (status, event, entry) = match item {
        Some(item) => {
            let list = list_for(&mut *tx, &line.retailer).await?;
            let (s, ev, entry) = buy(&mut *tx, line.receipt_id, line.purchased_at, list, item).await?;
            let day: String = sqlx::query_scalar("SELECT to_char(COALESCE(day, purchased_at::date), 'YYYY-MM-DD') FROM receipts WHERE id = $1")
                .bind(line.receipt_id)
                .fetch_one(&mut *tx)
                .await?;
            let priced = Line {
                raw: String::new(),
                name: line.name.clone(),
                quantity: line.quantity,
                size: line.size.clone(),
                price_cents: line.price_cents.map(i64::from),
                code: None,
                kroger_upc: false,
            };
            note_price(&mut *tx, line.receipt_id, &line.retailer, &day, item, line.gtin14.as_deref(), &priced).await?;
            (s, Some(ev), entry)
        }
        None => ("ignored", None, None),
    };
    sqlx::query(
        "UPDATE receipt_lines SET status = $2, item_id = $3, match_how = $4, event_id = $5, candidates = '{}', resolved_at = now(), resolved_by = $6, entry_id = $7 WHERE id = $1",
    )
    .bind(line.id)
    .bind(status)
    .bind(item)
    .bind(how)
    .bind(event)
    .bind(who)
    .bind(entry)
    .execute(tx)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Routes.
// ---------------------------------------------------------------------------

/// Take a receipt back: its purchases leave the history, its ticked list lines are unticked, its prices go, the aliases
/// its "Remember this next time" created go (only those) and the receipt is deleted (a photo scan it came from is `ready`
/// again). A purchase another receipt of the same trip also points at (it was "covered" by it) stays while that receipt
/// does: the list line it ticked is handed to that receipt, so taking the last one back takes the purchase back too.
pub async fn undo(db: &PgPool, receipt_id: Uuid) -> AppResult<Value> {
    let mut tx = db.begin().await?;
    receipt_turn(&mut tx).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM receipts WHERE id = $1)").bind(receipt_id).fetch_one(&mut *tx).await?;
    if !exists {
        return Err(AppError::NotFound("no such receipt"));
    }
    // Lines that bought AND lines that were covered by a purchase: the last receipt that points at a purchase takes it back.
    let rows: Vec<(Uuid, i64, Option<Uuid>, String)> =
        sqlx::query_as("SELECT item_id, event_id, entry_id, status FROM receipt_lines WHERE receipt_id = $1 AND status IN ('bought', 'covered') AND item_id IS NOT NULL AND event_id IS NOT NULL ORDER BY line_no")
            .bind(receipt_id)
            .fetch_all(&mut *tx)
            .await?;
    let (mut taken, mut kept) = (0, 0);
    for (item, event, entry, status) in rows {
        let other: Option<Uuid> = sqlx::query_scalar("SELECT id FROM receipt_lines WHERE event_id = $1 AND receipt_id <> $2 ORDER BY id LIMIT 1")
            .bind(event)
            .bind(receipt_id)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(other) = other {
            if let Some(entry) = entry {
                sqlx::query("UPDATE receipt_lines SET entry_id = $2 WHERE id = $1 AND entry_id IS NULL").bind(other).bind(entry).execute(&mut *tx).await?;
            }
            if status == "bought" {
                kept += 1;
            }
            continue;
        }
        if store::undo_receipt_purchase(&mut tx, item, event, entry).await? {
            taken += 1;
        }
    }
    sqlx::query("DELETE FROM receipt_aliases WHERE receipt_id = $1").bind(receipt_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE receipt_scans SET state = 'ready', receipt_id = NULL, updated_at = now() WHERE receipt_id = $1")
        .bind(receipt_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM receipts WHERE id = $1").bind(receipt_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({ "undone": true, "counts": { "bought": taken, "kept": kept } }))
}

async fn undo_route(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    Ok(Json(undo(&app.db, id).await?))
}

/// What an item cost on the receipts (newest first).
async fn item_prices(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let rows: Vec<(String, chrono::NaiveDate, i32, i32, String)> =
        sqlx::query_as("SELECT retailer, day, cents, quantity, size FROM price_observations WHERE item_id = $1 ORDER BY day DESC, id DESC LIMIT 100")
            .bind(id)
            .fetch_all(&app.db)
            .await?;
    Ok(Json(
        json!({ "prices": rows.into_iter().map(|(r, d, c, q, s)| json!({ "retailer": r, "day": d.to_string(), "cents": c, "quantity": q, "size": s })).collect::<Vec<_>>() }),
    ))
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/receipts/{id}/undo", post(undo_route))
        .route("/api/v1/items/{id}/prices", get(item_prices))
        .route("/api/v1/receipts", get(list).post(post_receipt))
        .route("/api/v1/receipts/review", get(review_queue))
        .route("/api/v1/receipts/lines/{id}/confirm", post(confirm))
        .route("/api/v1/receipts/lines/{id}/ignore", post(ignore))
        .route("/api/v1/receipts/aliases", get(aliases).delete(forget_alias))
        .route("/api/v1/receipts/{id}", get(one))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptBody {
    retailer: Option<String>,
    text: Option<String>,
    json: Option<Value>,
    purchased_at: Option<String>,
}

/// Read a receipt and log what it certainly says. Sending the same receipt again changes nothing.
async fn post_receipt(State(app): State<App>, headers: HeaderMap, Json(body): Json<ReceiptBody>) -> AppResult<Json<Value>> {
    let who = crate::who(&headers);
    Ok(Json(
        ingest(
            &app.db,
            Ingest {
                retailer: body.retailer.as_deref(),
                text: body.text.as_deref(),
                json: body.json.as_ref(),
                purchased_at: body.purchased_at.as_deref(),
                who: &who,
                tz: &app.cfg.tz,
            },
        )
        .await?,
    ))
}

async fn list(State(app): State<App>) -> AppResult<Json<Value>> {
    type Row = (Uuid, String, DateTime<Utc>, String, Option<i32>, i64, i64, i64, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT r.id, r.retailer, r.purchased_at, r.format, r.total_cents, count(l.id),
                count(*) FILTER (WHERE l.status = 'bought'), count(*) FILTER (WHERE l.status = 'covered'),
                count(*) FILTER (WHERE l.status = 'pending'), count(*) FILTER (WHERE l.status = 'ignored')
           FROM receipts r LEFT JOIN receipt_lines l ON l.receipt_id = r.id
          GROUP BY r.id ORDER BY r.purchased_at DESC LIMIT 50",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({ "receipts": rows.into_iter().map(|(id, retailer, at, format, total, lines, bought, covered, pending, ignored)| json!({
        "id": id, "retailer": retailer, "purchasedAt": at, "format": format, "totalCents": total,
        "counts": { "lines": lines, "bought": bought, "covered": covered, "pending": pending, "ignored": ignored },
    })).collect::<Vec<_>>() })))
}

async fn one(State(app): State<App>, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let mut conn = app.db.acquire().await?;
    Ok(Json(report(&mut conn, id, false, 0).await?))
}

async fn review_queue(State(app): State<App>) -> AppResult<Json<Value>> {
    Ok(Json(review(&app.db).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmBody {
    item_id: Uuid,
    /// Remember this answer for the same product, code and printed name (default NO: one mistap must not decide
    /// every later receipt; the phone sends true only when the person ticks "Remember this next time").
    remember: Option<bool>,
}

async fn confirm(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<ConfirmBody>) -> AppResult<Json<Value>> {
    Ok(Json(answer(&app.db, id, Answer::Item(body.item_id), body.remember.unwrap_or(false), &crate::who(&headers)).await?))
}

/// What a person asked the review to remember, with the item each answer points at.
async fn aliases(State(app): State<App>) -> AppResult<Json<Value>> {
    type AliasRow = (String, String, Option<Uuid>, Option<String>, String, DateTime<Utc>);
    let rows: Vec<AliasRow> = sqlx::query_as(
        "SELECT a.kind, a.key, a.item_id, i.name, a.confirmed_by, a.confirmed_at
           FROM receipt_aliases a LEFT JOIN items i ON i.id = a.item_id ORDER BY a.confirmed_at DESC, a.kind, a.key",
    )
    .fetch_all(&app.db)
    .await?;
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(kind, key, item_id, item_name, by, at)| json!({ "kind": kind, "key": key, "itemId": item_id, "itemName": item_name, "confirmedBy": by, "confirmedAt": at }))
        .collect();
    Ok(Json(json!({ "aliases": list })))
}

#[derive(Deserialize)]
struct AliasKey {
    kind: String,
    key: String,
}

/// Forget one saved answer. Purchases already logged because of it stay as they are; the next receipt just asks again.
async fn forget_alias(State(app): State<App>, axum::extract::Query(q): axum::extract::Query<AliasKey>) -> AppResult<Json<Value>> {
    let n = sqlx::query("DELETE FROM receipt_aliases WHERE kind = $1 AND key = $2").bind(&q.kind).bind(&q.key).execute(&app.db).await?.rows_affected();
    if n == 0 {
        return Err(AppError::NotFound("no such saved answer"));
    }
    Ok(Json(json!({ "forgotten": true })))
}

#[derive(Deserialize)]
struct IgnoreBody {
    /// Also ignore the same thing from now on (default no).
    remember: Option<bool>,
}

async fn ignore(State(app): State<App>, headers: HeaderMap, Path(id): Path<Uuid>, Json(body): Json<IgnoreBody>) -> AppResult<Json<Value>> {
    let remember = body.remember.unwrap_or(false);
    Ok(Json(answer(&app.db, id, Answer::Ignore, remember, &crate::who(&headers)).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRED: &str = include_str!("../tests/fixtures/receipts/fred_meyer.txt");
    const COSTCO: &str = include_str!("../tests/fixtures/receipts/costco.txt");
    const TARGET: &str = include_str!("../tests/fixtures/receipts/target.txt");
    const KROGER: &str = include_str!("../tests/fixtures/receipts/kroger_purchase_history.json");

    fn lines_of(p: &Parsed) -> Vec<&str> {
        p.lines.iter().map(|l| l.name.as_str()).collect()
    }

    #[test]
    fn prices_in_cents_with_signs() {
        assert_eq!(price_token("3.49"), Some(349));
        assert_eq!(price_token("$1,234.56"), Some(123_456));
        assert_eq!(price_token("-0.50"), Some(-50));
        assert_eq!(price_token("0.50-"), Some(-50));
        assert_eq!(price_token("3.5"), None);
        assert_eq!(price_token("12"), None);
        assert_eq!(price_token("1.99/lb"), None);
    }

    #[test]
    fn a_fred_meyer_text_receipt() {
        let p = parse_text(FRED);
        assert_eq!(p.retailer.as_deref(), Some("fred_meyer"));
        assert_eq!(p.id.as_deref(), Some("4821009311772650"));
        let d = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap().and_hms_opt(17, 42, 0).unwrap();
        assert_eq!(p.when, Some(When::Local(d)));
        assert_eq!(p.total_cents, Some(3410));
        assert_eq!(lines_of(&p), ["BANANAS", "EGGS", "CHEDDAR CHEESE", "BUTTER", "OATLY OAT MILK", "FM 2% MILK GAL", "KRO PAPER TWL"]);
        let by = |n: &str| p.lines.iter().find(|l| l.name == n).unwrap().clone();
        assert_eq!((by("BANANAS").price_cents, by("BANANAS").size.as_str()), (Some(96), "1.62 lb"), "weight line under a name");
        assert_eq!((by("EGGS").size.as_str(), by("EGGS").price_cents), ("12 CT", Some(329)));
        assert_eq!((by("BUTTER").quantity, by("BUTTER").price_cents), (2, Some(858)), "2 @ 4.29 belongs to the line above");
        assert_eq!(by("OATLY OAT MILK").code.as_deref(), Some("0019064664101"));
        assert_eq!(by("OATLY OAT MILK").size, "64OZ");
        assert!(p.skipped >= 5, "savings, subtotal, tax, total, visa and thanks are not items");
    }

    #[test]
    fn a_costco_receipt_with_item_numbers_and_an_instant_discount() {
        let p = parse_text(COSTCO);
        assert_eq!(p.retailer.as_deref(), Some("costco"));
        assert_eq!(p.id.as_deref(), Some("123-456-4-789"));
        assert_eq!(lines_of(&p), ["EGGS", "KS BATH TISSUE", "OLIVE OIL"]);
        assert_eq!(p.lines[0].code.as_deref(), Some("1000001"));
        assert_eq!(p.lines[0].size, "24CT");
        assert_eq!(p.lines[1].price_cents, Some(2199));
        assert_eq!(p.total_cents, Some(4847));
    }

    #[test]
    fn a_target_receipt_with_dpci_codes() {
        let p = parse_text(TARGET);
        assert_eq!(p.retailer.as_deref(), Some("target"));
        assert_eq!(p.id.as_deref(), Some("102030405"));
        assert_eq!(lines_of(&p), ["SPAGHETTI", "GV YOGURT"]);
        assert_eq!(p.lines[0].code.as_deref(), Some("073-01-0123"));
        let (source, _, norm) = code_of("target", &p.lines[0]).unwrap();
        assert_eq!(source, products::Source::TargetDpci);
        assert_eq!(norm, Err(NoGtin::StoreId));
    }

    #[test]
    fn no_date_means_no_date_never_a_guess() {
        let p = parse_text("FRED MEYER\nMILK 3.49 F\n");
        assert_eq!(p.when, None);
        assert_eq!(p.id, None);
        assert_eq!(p.lines.len(), 1);
    }

    #[test]
    fn a_kroger_purchase_history_export() {
        let v: Value = serde_json::from_str(KROGER).unwrap();
        let all = parse_kroger(&v);
        assert_eq!(all.len(), 1);
        let p = &all[0];
        assert_eq!(p.retailer.as_deref(), Some("fred_meyer"));
        assert_eq!(p.id.as_deref(), Some("FM-0123-20261215-0001"));
        assert!(matches!(p.when, Some(When::Utc(_))));
        assert_eq!(lines_of(p), ["Fred Meyer 2% Reduced Fat Milk Gallon", "Oatly Dairy Free Original Oatmilk", "Banana", "Swanson Chicken Broth 32 oz"]);
        assert_eq!(p.lines[1].quantity, 2);
        assert_eq!(p.lines[1].price_cents, Some(499), "what was paid, not the regular price");
        assert_eq!(p.lines[3].price_cents, Some(279), "a price as a string");
        assert_eq!(p.skipped, 2, "the bag fee and the coupon");
        let (source, _, norm) = code_of("fred_meyer", &p.lines[0]).unwrap();
        assert_eq!(source, products::Source::KrogerUpc13);
        assert_eq!(norm, Ok("00011110415509".to_string()), "Kroger's check-dropped upc becomes the real GTIN-14");
    }

    #[test]
    fn a_bare_receipt_and_an_array_of_receipts_are_read_too() {
        let one = json!({ "receiptId": "A1", "purchaseDate": "2026-12-01", "lineItems": [{ "name": "Milk", "upc": "0001111041550", "price": 3.49 }] });
        assert_eq!(parse_kroger(&one).len(), 1);
        assert_eq!(parse_kroger(&json!([one.clone(), one.clone()])).len(), 2);
        assert_eq!(parse_kroger(&json!({ "data": [one] })).len(), 1);
        assert!(parse_kroger(&json!("nope")).is_empty());
    }

    #[test]
    fn retailer_names() {
        assert_eq!(retailer_key("Fred Meyer").as_deref(), Some("fred_meyer"));
        assert_eq!(retailer_key("KROGER").as_deref(), Some("fred_meyer"));
        assert_eq!(retailer_key("Natural Grocers").as_deref(), Some("natural_grocers"));
        assert_eq!(retailer_key("  ").as_deref(), None);
    }

    #[test]
    fn evidence_is_combined_without_guessing() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(combine(&[a], None, vec![b]), Decision::Item(a, "gtin"));
        assert_eq!(combine(&[a], Some(a), vec![]), Decision::Item(a, "gtin"));
        assert_eq!(combine(&[], Some(b), vec![a]), Decision::Item(b, "name"));
        assert_eq!(combine(&[a], Some(b), vec![]), Decision::Ask(vec![a, b]), "the GTIN and the name disagree");
        assert_eq!(combine(&[a, b], None, vec![]), Decision::Ask(vec![a, b]), "a GTIN shared by two items");
        assert_eq!(combine(&[], None, vec![a]), Decision::Ask(vec![a]), "suggestions are never a decision");
    }

    #[test]
    fn suggestions_are_items_whose_every_word_is_in_the_line() {
        let item = |n: u128, name: &str| (Uuid::from_u128(n), name.to_string(), name.to_lowercase());
        let items = vec![item(1, "Milk"), item(2, "Oat Milk"), item(3, "Oat"), item(4, "Paper Towels"), item(5, "Egg white")];
        let got = suggest(&name_key("OATLY OAT MILK"), &items);
        assert_eq!(got, vec![Uuid::from_u128(2), Uuid::from_u128(1), Uuid::from_u128(3)]);
        assert_eq!(suggest(&name_key("Paper Towel 6 roll"), &items), vec![Uuid::from_u128(4)]);
        assert!(suggest(&name_key("KRO PAPER TWL"), &items).is_empty());
    }
}
