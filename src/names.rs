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

/// "eggs and milk", "eggs, milk and flour" -> ["eggs", "milk", "flour"]. One name when there is no
/// separator, no empty part, or more than eight parts (that is a sentence, not a shopping list).
/// Only a way to try: the caller keeps the whole phrase when it is itself a known item ("mac and cheese").
pub fn split_spoken(text: &str) -> Vec<String> {
    let words: Vec<String> = text.replace(',', " , ").split_whitespace().map(String::from).collect();
    let mut parts: Vec<Vec<&str>> = vec![vec![]];
    for w in &words {
        if w == "," || w.eq_ignore_ascii_case("and") {
            parts.push(vec![]);
        } else {
            if let Some(p) = parts.last_mut() {
                p.push(w.as_str());
            }
        }
    }
    if parts.len() < 2 || parts.len() > 8 || parts.iter().any(|p| p.is_empty()) {
        return vec![key(text)];
    }
    parts.iter().map(|p| p.join(" ").to_lowercase()).collect()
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
}
