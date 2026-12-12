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

#[cfg(test)]
mod tests {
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
