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
}
