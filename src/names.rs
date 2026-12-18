//! Turning what someone typed or said into a catalog lookup key.

/// Lowercase with single spaces: "  Paper   Towels " -> "paper towels".
pub fn key(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Display form for a brand-new item: first letter capitalised, rest as typed.
pub fn display(text: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => clean,
    }
}

/// Keys to try, best first: as given, then simple singular/plural forms.
pub fn variants(text: &str) -> Vec<String> {
    let k = key(text);
    let mut out = vec![k.clone()];
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    if let Some(stem) = k.strip_suffix("ies") {
        push(format!("{stem}y"));
    }
    if let Some(stem) = k.strip_suffix("es") {
        push(stem.to_string());
    }
    if let Some(stem) = k.strip_suffix('s') {
        push(stem.to_string());
    }
    push(format!("{k}s"));
    push(format!("{k}es"));
    out
}

/// How a name is said out loud: lowercase ASCII letters and spaces only.
pub fn spoken(name: &str) -> String {
    let plain: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            '-' => ' ',
            other => other,
        })
        .filter(|c| c.is_ascii_lowercase() || *c == ' ')
        .collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A plural people might say for a one-word name ("apple" -> "apples").
pub fn spoken_plural(spoken: &str) -> Option<String> {
    if spoken.contains(' ') || spoken.is_empty() || ["s", "x", "ch", "sh"].iter().any(|end| spoken.ends_with(end)) {
        return None;
    }
    let vowel_before_y = spoken.len() >= 2 && "aeiou".contains(&spoken[spoken.len() - 2..spoken.len() - 1]);
    Some(match spoken.strip_suffix('y') {
        Some(stem) if !vowel_before_y => format!("{stem}ies"),
        _ => format!("{spoken}s"),
    })
}

/// A rough "how it sounds" key: spoken letters, no spaces, doubled letters once
/// ("Za'atar" -> "zatar", "Fred Meyer" -> "fredmeyer").
fn sound(text: &str) -> String {
    let mut out = String::new();
    for c in spoken(text).chars().filter(|c| *c != ' ') {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}

/// For speech: the one name that sounds nearly like what was heard ("Zatter" ->
/// "Za'atar", "Fred Mayer" -> "Fred Meyer"). Short names must be within one letter,
/// longer ones two; a tie or nothing close enough gives None.
pub fn closest(heard: &str, names: &[String]) -> Option<usize> {
    let wanted = sound(heard);
    let first = wanted.chars().next()?;
    let allowed = match wanted.len() {
        0..=4 => return None,
        5..=9 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, usize)> = None;
    let mut tie = false;
    for (at, name) in names.iter().enumerate() {
        let key = sound(name);
        if !key.starts_with(first) {
            continue;
        }
        let d = edits(&wanted, &key).min(edits(wanted.trim_end_matches('s'), key.trim_end_matches('s')));
        if d > allowed {
            continue;
        }
        match best {
            Some((_, b)) if d > b => {}
            Some((_, b)) if d == b => tie = true,
            _ => {
                best = Some((at, d));
                tie = false;
            }
        }
    }
    if !tie && best.is_some() {
        return best.map(|(at, _)| at);
    }
    // Speech gets vowels wrong more than consonants ("Zoter" for Za'atar): the one
    // name with the same consonants, if there are at least three of them.
    let bones = |s: &str| -> String { sound(s).chars().filter(|c| !"aeiouy".contains(*c)).collect() };
    let wanted = bones(heard);
    if wanted.len() < 3 {
        return None;
    }
    let same: Vec<usize> = names.iter().enumerate().filter(|(_, n)| bones(n) == wanted).map(|(at, _)| at).collect();
    if same.len() == 1 {
        Some(same[0])
    } else {
        None
    }
}

/// Things that are said with an "and" in the middle and bought as ONE product. They are only kept whole when the
/// catalog does not already know every part as its own item ("salt and pepper" with Salt and Pepper in the catalog is
/// two items). Lowercase, words as the speech recognizer writes them.
const ONE_PRODUCT: &[&str] = &[
    "half and half",
    "mac and cheese",
    "macaroni and cheese",
    "peanut butter and jelly",
    "salt and vinegar",
    "salt and pepper",
    "sour cream and onion",
    "cookies and cream",
    "pork and beans",
    "rice and beans",
    "fish and chips",
    "oil and vinegar",
    "sweet and sour",
    "bread and butter",
    "lemon and pepper",
    "black and white",
    "hot and sour",
];

/// "eggs and milk", "eggs, milk and flour", "eggs, and milk" -> ["eggs", "milk", "flour"]. One name when there is no
/// separator, an empty part ("eggs and and milk"), or more than eight parts (that is a sentence, not a shopping list).
/// Only a way to try: the caller keeps the whole phrase when it is itself a known item ("mac and cheese").
pub fn split_spoken(text: &str) -> Vec<String> {
    split(text, false)
}

/// The same, but an "and" inside a product that is said with it ("half and half", "salt and vinegar chips") is not a
/// separator.
pub fn split_spoken_whole_products(text: &str) -> Vec<String> {
    split(text, true)
}

/// Does the phrase look like a list (a comma or an "and" that separates)? When it does but `split_spoken` gives one
/// part, the phrase is broken ("eggs and and milk") and must not become an item's name.
pub fn looks_like_list(text: &str, keep_products: bool) -> bool {
    let toks = tokens(text);
    toks.iter().enumerate().any(|(i, t)| is_separator(&toks, i, t, keep_products))
}

fn tokens(text: &str) -> Vec<String> {
    text.replace(',', " , ").split_whitespace().map(str::to_lowercase).collect()
}

/// Is token `i` a separator? A comma always is; "and" is, unless it sits inside a one-product phrase (when asked).
fn is_separator(toks: &[String], i: usize, t: &str, keep_products: bool) -> bool {
    if t == "," {
        return true;
    }
    if t != "and" {
        return false;
    }
    if !keep_products {
        return true;
    }
    !ONE_PRODUCT.iter().any(|p| {
        let w: Vec<&str> = p.split(' ').collect();
        let at = w.iter().position(|x| *x == "and").unwrap_or(0);
        i >= at && toks.len() >= i - at + w.len() && w.iter().enumerate().all(|(k, x)| toks[i - at + k] == *x)
    })
}

fn split(text: &str, keep_products: bool) -> Vec<String> {
    let toks = tokens(text);
    let mut parts: Vec<Vec<&str>> = vec![vec![]];
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i].as_str();
        if is_separator(&toks, i, t, keep_products) {
            // ", and" (the Oxford comma) is ONE separator.
            if t == "," && toks.get(i + 1).is_some_and(|n| n == "and") && is_separator(&toks, i + 1, "and", keep_products) {
                i += 1;
            }
            parts.push(vec![]);
        } else if let Some(p) = parts.last_mut() {
            p.push(t);
        }
        i += 1;
    }
    if parts.len() < 2 || parts.len() > 8 || parts.iter().any(|p| p.is_empty()) {
        return vec![key(text)];
    }
    parts.iter().map(|p| p.join(" ")).collect()
}

/// Is `part` (one piece of a spoken list) something worth making a NEW catalog item of? Used only for parts the catalog
/// does not know, so a mis-split never leaves a junk item behind. Up to three words of letters, none a filler word at an
/// end ("the", "of", "with"), at least three letters, and not a run of words that are each already an item with nothing
/// between them ("eggs milk": two items said without a separator, which only the person can sort out).
/// `known_word` says whether a single word is an item the catalog knows.
pub fn plausible_new_item(part: &str, known_word: &dyn Fn(&str) -> bool) -> bool {
    const FILLER: &[&str] = &["and", "or", "the", "a", "an", "of", "with", "to", "for", "in", "on", "at", "some", "my", "more", "any", "then", "also", "plus"];
    let words: Vec<&str> = part.split_whitespace().collect();
    let (Some(first), Some(last)) = (words.first(), words.last()) else { return false };
    if words.len() > 3 || FILLER.contains(first) || FILLER.contains(last) {
        return false;
    }
    if !words.iter().all(|w| w.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-')) {
        return false;
    }
    if part.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        return false;
    }
    !(words.len() >= 2 && words.iter().all(|w| known_word(w)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn near_names_are_found_when_heard_slightly_wrong() {
        let names: Vec<String> = ["Za'atar", "Butter", "Fred Meyer", "Natural Grocers", "Target", "Eggs"].map(String::from).to_vec();
        let at = |heard: &str| super::closest(heard, &names).map(|i| names[i].as_str());
        assert_eq!(at("Zatter"), Some("Za'atar"));
        assert_eq!(at("Zoter"), Some("Za'atar"));
        assert_eq!(at("Sadder"), None);
        assert_eq!(at("Fred Mayer"), Some("Fred Meyer"));
        assert_eq!(at("natural groceries"), Some("Natural Grocers"));
        assert_eq!(at("paprika"), None);
        assert_eq!(at("egg"), None);
        assert_eq!(at("costco"), None);
    }

    use super::*;

    #[test]
    fn key_normalises_case_and_spacing() {
        assert_eq!(key("  Paper   Towels "), "paper towels");
    }

    #[test]
    fn display_capitalises_only_the_first_letter() {
        assert_eq!(display("birthday  candles"), "Birthday candles");
        assert_eq!(display(""), "");
    }

    #[test]
    fn variants_cover_singular_and_plural() {
        assert!(variants("Eggs").contains(&"egg".to_string()));
        assert!(variants("egg").contains(&"eggs".to_string()));
        assert!(variants("Sweet Potatoes").contains(&"sweet potato".to_string()));
        assert!(variants("berries").contains(&"berry".to_string()));
        assert_eq!(variants("Milk")[0], "milk");
    }

    #[test]
    fn spoken_forms_are_plain_words() {
        assert_eq!(spoken("Pickled jalapeño"), "pickled jalapeno");
        assert_eq!(spoken("Za'atar"), "zaatar");
        assert_eq!(spoken("Sun-dried tomato in oil"), "sun dried tomato in oil");
        assert_eq!(spoken_plural("apple").as_deref(), Some("apples"));
        assert_eq!(spoken_plural("berry").as_deref(), Some("berries"));
        assert_eq!(spoken_plural("eggs"), None);
        assert_eq!(spoken_plural("olive oil"), None);
    }
}

#[cfg(test)]
mod split_tests {
    use super::split_spoken;

    #[test]
    fn splits_lists_but_keeps_single_names_whole() {
        assert_eq!(split_spoken("eggs and milk"), ["eggs", "milk"]);
        assert_eq!(split_spoken("eggs, milk and flour"), ["eggs", "milk", "flour"]);
        assert_eq!(split_spoken("  Eggs  AND Milk "), ["eggs", "milk"]);
        assert_eq!(split_spoken("oat milk"), ["oat milk"]);
        assert_eq!(split_spoken("eggs and"), ["eggs and"]);
        assert_eq!(split_spoken("and eggs"), ["and eggs"]);
        assert_eq!(split_spoken("a, b, c, d, e, f, g, h, i"), ["a, b, c, d, e, f, g, h, i"]);
    }

    #[test]
    fn an_oxford_comma_is_one_separator_and_products_stay_whole_on_request() {
        use super::{looks_like_list, plausible_new_item, split_spoken_whole_products as whole};
        assert_eq!(split_spoken("eggs, and milk"), ["eggs", "milk"]);
        assert_eq!(split_spoken("oat milk, eggs, and flour"), ["oat milk", "eggs", "flour"]);
        // Broken lists stay one phrase (and `looks_like_list` says the caller must not make an item of it).
        for broken in ["eggs and and milk", "and", "eggs and, milk", "eggs,, milk"] {
            assert_eq!(split_spoken(broken).len(), 1, "{broken}");
            assert!(looks_like_list(broken, true), "{broken}");
        }
        // "half and half" and friends are one product when asked; a plain split would make "half" and "half".
        assert_eq!(split_spoken("half and half"), ["half", "half"]);
        assert_eq!(whole("half and half"), ["half and half"]);
        assert_eq!(whole("Mac and Cheese"), ["mac and cheese"]);
        assert_eq!(whole("salt and vinegar chips"), ["salt and vinegar chips"]);
        assert_eq!(whole("eggs and half and half"), ["eggs", "half and half"]);
        assert_eq!(whole("half and half and eggs"), ["half and half", "eggs"]);
        assert_eq!(whole("eggs and milk"), ["eggs", "milk"]);
        assert!(!looks_like_list("half and half", true) && looks_like_list("half and half", false));
        assert!(!looks_like_list("oat milk", true));
        // A new item must look like one.
        let known = |w: &str| ["eggs", "milk", "bread", "salt"].contains(&w);
        assert!(plausible_new_item("kumquats", &known) && plausible_new_item("vinegar chips", &known) && plausible_new_item("oat milk", &known));
        for junk in ["eggs milk", "the garden", "of milk", "to", "ab", "milk with", "", "a b c d", "eggs 2"] {
            assert!(!plausible_new_item(junk, &known), "{junk:?}");
        }
    }
}
