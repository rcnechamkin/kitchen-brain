//! What gets said back, and the phrase file for the speech recognizer.
//! The server writes the reply so the voice assistant never has to guess
//! whether something worked.

use crate::names;

/// "eggs", "eggs and milk", "eggs, milk and flour".
pub fn join(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last),
    }
}

pub fn added(item: &str, list: &str, already: bool, known: bool) -> String {
    let item = item.to_lowercase();
    // Worded so the item never needs "is" or "are".
    if already {
        format!("You've already got {item} on the {list} list.")
    } else if known {
        format!("Okay, added {item} to the {list} list.")
    } else {
        format!("Okay, added {item} to the {list} list. That's a new one, so give it an aisle in the app.")
    }
}

/// A short "out of X" / "we need X" whose X is not in the catalog: nothing was added.
pub fn not_known_add(asked: &str) -> String {
    format!("I don't know {asked} yet, so I didn't add it. To add something new, say add {asked} to the list.")
}

/// "add eggs milk and bread": a list that cannot be told apart safely. Nothing was added.
pub fn unclear_add(asked: &str) -> String {
    format!("I heard {asked}, but I can't tell where one item ends and the next begins, so I didn't add anything. Say each item on its own, like add eggs to the list.")
}

/// One name from "add eggs and milk to the list".
pub struct AddedOne<'a> {
    pub item: &'a str,
    pub list: &'a str,
    pub already: bool,
    pub known: bool,
}

/// "Okay, added eggs and milk to the Fred Meyer list." Grouped by list; names already there and new
/// names are said once each, in as few words as it takes.
pub fn added_many(all: &[AddedOne]) -> String {
    let mut lists: Vec<&str> = vec![];
    for a in all.iter().filter(|a| !a.already) {
        if !lists.contains(&a.list) {
            lists.push(a.list);
        }
    }
    let out: Vec<String> = lists
        .iter()
        .map(|l| {
            let names: Vec<String> = all.iter().filter(|a| !a.already && a.list == *l).map(|a| a.item.to_lowercase()).collect();
            format!("{} to the {l} list", join(&names))
        })
        .collect();
    let said = if out.is_empty() { String::new() } else { format!("Okay, added {}.", join(&out)) };
    let already: Vec<String> = all.iter().filter(|a| a.already).map(|a| a.item.to_lowercase()).collect();
    let on_it = if already.is_empty() { String::new() } else { format!(" You've already got {} on the list.", join(&already)) };
    let new: Vec<String> = all.iter().filter(|a| !a.already && !a.known).map(|a| a.item.to_lowercase()).collect();
    let fresh = match new.len() {
        0 => String::new(),
        1 => " That's a new one, so give it an aisle in the app.".to_string(),
        _ => " Those are new, so give them an aisle in the app.".to_string(),
    };
    format!("{said}{on_it}{fresh}").trim().to_string()
}
pub fn have(item: Option<&str>, asked: &str) -> String {
    match item {
        Some(name) => format!("Okay, we have {}.", name.to_lowercase()),
        None => format!("I don't know {asked} yet."),
    }
}

pub fn low(item: Option<&str>, asked: &str) -> String {
    match item {
        Some(name) => format!("Okay, marked {} as running low.", name.to_lowercase()),
        None => format!("I don't know {asked} yet."),
    }
}

pub fn bought(item: Option<&str>, asked: &str) -> String {
    match item {
        Some(name) => format!("Okay, logged {} as bought.", name.to_lowercase()),
        None => format!("I don't know {asked} yet."),
    }
}

pub fn removed(found: Option<(&str, bool)>, asked: &str, list: Option<&str>) -> String {
    let from = list.map(|l| format!("the {l} list")).unwrap_or_else(|| "a list".to_string());
    match found {
        Some((name, true)) => match list {
            Some(l) => format!("Okay, took {} off the {l} list.", name.to_lowercase()),
            None => format!("Okay, took {} off the list.", name.to_lowercase()),
        },
        Some((name, false)) => format!("I didn't find {} on {from}.", name.to_lowercase()),
        None => format!("I don't know {asked} yet."),
    }
}

/// A store name that matched no list.
pub fn no_store(asked: &str) -> String {
    if asked.trim().is_empty() {
        "Which list? Say the store, like clear the Costco list.".to_string()
    } else {
        format!("I don't know a list called {}.", asked.trim())
    }
}

/// "Move X to the Y list."
pub fn moved(done: &crate::store::Moved, asked: &str, list: &str) -> String {
    use crate::store::Moved;
    match done {
        Moved::Unknown => format!("I don't know {asked} yet."),
        Moved::Added(name) => format!("Okay, added {} to the {list} list.", name.to_lowercase()),
        Moved::Moved { name, from } => format!("Okay, moved {} from {from} to {list}.", name.to_lowercase()),
        Moved::Already(name) => format!("You've already got {} on the {list} list.", name.to_lowercase()),
    }
}

/// "Clear the Y list."
pub fn cleared(list: &str, open: &[String]) -> String {
    match open.len() {
        0 => format!("Nothing on the {list} list to clear."),
        1 => format!("Okay, cleared {} off the {list} list. It's saved in the app as {}.", open[0].to_lowercase(), crate::store::cleared_set(list)),
        n => format!("Okay, cleared {n} things off the {list} list. They're saved in the app as {}.", crate::store::cleared_set(list)),
    }
}

pub fn read_list(list: &str, open: &[String]) -> String {
    const MOST: usize = 8;
    let words: Vec<String> = open.iter().map(|n| n.to_lowercase()).collect();
    match words.len() {
        0 => format!("Nothing on the {list} list."),
        1 => format!("One thing on the {list} list: {}.", words[0]),
        n if n <= MOST => format!("{n} things on the {list} list: {}.", join(&words)),
        n => format!("{n} things on the {list} list. The first {MOST} are {}.", join(&words[..MOST])),
    }
}

/// "Do we have X?" Worded so the item name never needs "is" or "are".
pub fn check(found: Option<(&str, &str, Option<&str>)>, asked: &str) -> String {
    let Some((name, state, on_list)) = found else {
        return format!("I don't know {asked} yet.");
    };
    let name = name.to_lowercase();
    let listed = on_list.map(|l| format!(" Already on the {l} list.")).unwrap_or_default();
    match state {
        "STOCKED" => format!("Yes, we have {name}.{listed}"),
        "LOW" => format!("We're running low on {name}.{listed}"),
        "OUT" => format!("No, we're out of {name}.{listed}"),
        _ if on_list.is_some() => format!("Not sure.{listed}"),
        _ => format!("Not sure. Nobody has marked {name} yet."),
    }
}

/// "What's running low?"
pub fn running_low(low: &[String], out: &[String]) -> String {
    const MOST: usize = 8;
    let say = |names: &[String]| {
        let words: Vec<String> = names.iter().take(MOST).map(|n| n.to_lowercase()).collect();
        let more = names.len().saturating_sub(MOST);
        if more > 0 {
            format!("{}, and {more} more", words.join(", "))
        } else {
            join(&words)
        }
    };
    match (low.is_empty(), out.is_empty()) {
        (true, true) => "Nothing's marked as running low.".to_string(),
        (false, true) => format!("Running low: {}.", say(low)),
        (true, false) => format!("Nothing's running low. Out of {}.", say(out)),
        (false, false) => format!("Running low: {}. Out of {}.", say(low), say(out)),
    }
}

/// "eggs or milk", "eggs, milk or flour".
pub fn join_or(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {}", rest.join(", "), last),
    }
}

/// "Undo that": what came back off, or that there was nothing to take back.
pub fn undone(found: Option<(&str, &str)>) -> String {
    match found {
        Some((name, list)) => format!("Okay, took {} back off the {list} list.", name.to_lowercase()),
        None => "Nothing was added in the last ten minutes, so there's nothing to undo.".to_string(),
    }
}

/// "Undo that" after one or several lines went on: "took eggs and milk back off the Fred Meyer list."
pub fn undone_many(all: &[(String, String)]) -> String {
    match all {
        [] => undone(None),
        [(name, list)] => undone(Some((name, list))),
        _ => {
            let mut lists: Vec<&str> = vec![];
            for (_, l) in all {
                if !lists.contains(&l.as_str()) {
                    lists.push(l);
                }
            }
            let parts: Vec<String> = lists
                .iter()
                .map(|l| {
                    let names: Vec<String> = all.iter().filter(|(_, x)| x == l).map(|(n, _)| n.to_lowercase()).collect();
                    format!("{} off the {l} list", join(&names))
                })
                .collect();
            format!("Okay, took {} back.", join(&parts))
        }
    }
}

/// "What can we make tonight?" From the ranked recipes (best first); no model.
pub fn can_make(ranked: &[crate::recipes::RecipeView]) -> String {
    use crate::recipes::Need;
    let lower = |s: &str| s.to_lowercase();
    if ranked.is_empty() {
        return "There aren't any recipes yet. Add some in the app.".to_string();
    }
    let ready: Vec<String> = ranked.iter().filter(|r| r.status == "ready").take(3).map(|r| lower(&r.name)).collect();
    if !ready.is_empty() {
        return format!("You could make {}.", join_or(&ready));
    }
    let items = |r: &crate::recipes::RecipeView, need: Need| -> Vec<String> {
        r.lines.iter().filter(|l| l.need == need).filter_map(|l| l.item.as_ref().map(|i| lower(&i.name))).take(3).collect()
    };
    let best = &ranked[0];
    if best.status == "check" {
        return format!("Maybe {}. Check for {} first.", lower(&best.name), join(&items(best, Need::Check)));
    }
    format!("Nothing's ready. {} only needs {}.", best.name, join(&items(best, Need::Missing)))
}

/// How "send the Fred Meyer list to my cart" went.
pub enum CartSaid<'a> {
    /// No Kroger keys on the server.
    Off,
    /// No list is set as the Kroger store's.
    NoList,
    NotConnected,
    /// Kroger didn't answer, or turned it down.
    Trouble,
    Done {
        list: &'a str,
        sent: usize,
        already: usize,
        pick: usize,
    },
}

fn things(n: usize) -> String {
    if n == 1 {
        "one thing".to_string()
    } else {
        format!("{n} things")
    }
}

/// "Send the Fred Meyer list to my cart": how many went in, and how many still need a
/// product picked. Only ever the cart: checking out is the person's.
pub fn kroger_cart(said: CartSaid) -> String {
    let (list, sent, already, pick) = match said {
        CartSaid::Off => return "Kroger isn't set up yet.".to_string(),
        CartSaid::NoList => return "Pick which list shops at Kroger in the app first.".to_string(),
        CartSaid::NotConnected => return "Your Kroger account isn't connected yet.".to_string(),
        CartSaid::Trouble => return "I couldn't reach Kroger. Try again in a bit.".to_string(),
        CartSaid::Done { list, sent, already, pick } => (list, sent, already, pick),
    };
    let to_pick = match pick {
        0 => String::new(),
        1 => " One still needs a product picked in the app.".to_string(),
        n => format!(" {n} still need a product picked in the app."),
    };
    let before = match already {
        0 => String::new(),
        1 => " One was already in it.".to_string(),
        n => format!(" {n} were already in it."),
    };
    match (sent, already, pick) {
        (0, 0, 0) => format!("Nothing on the {list} list to send."),
        (0, _, 0) => "Everything's already in your Kroger cart.".to_string(),
        (0, 0, _) => format!("Nothing went in yet.{to_pick}"),
        (0, _, _) => format!("Nothing new went in.{before}{to_pick}"),
        (n, _, _) => format!("Okay, sent {} to your Kroger cart.{before}{to_pick}", things(n)),
    }
}

/// Words for "the list" that name no store in particular.
pub const ANY_LIST: [&str; 3] = ["shopping", "grocery", "groceries"];

/// Custom sentences for speech-to-phrase, which only recognises phrases it was
/// trained on: every item and every store that can be spoken is listed by name.
pub fn sentences_yaml(item_names: &[String], store_names: &[String]) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut rows = String::new();
    let mut push = |said: String, name: &str| {
        if !said.is_empty() && seen.insert(said.clone()) {
            rows.push_str(&format!("      - in: \"{said}\"\n        out: \"{}\"\n", name.replace('"', "")));
        }
    };
    for name in item_names {
        push(names::spoken(name), name);
    }
    for name in item_names {
        if let Some(plural) = names::spoken_plural(&names::spoken(name)) {
            push(plural, name);
        }
    }
    let mut stores = String::new();
    let mut said_stores = std::collections::HashSet::new();
    let mut store = |said: String, name: &str| {
        if !said.is_empty() && said_stores.insert(said.clone()) {
            stores.push_str(&format!("      - in: \"{said}\"\n        out: \"{}\"\n", name.replace('"', "")));
        }
    };
    for word in ANY_LIST {
        store(word.to_string(), word);
    }
    for name in store_names {
        let said = names::spoken(name);
        // People say "Fred Meyers" and "Targets" as often as not.
        if !said.ends_with('s') {
            store(format!("{said}s"), name);
        }
        store(said, name);
    }
    format!(
        r#"# Generated by Kitchen Brain (GET /api/v1/voice/sentences.yaml). Do not edit by hand.
language: "en"
intents:
  KitchenVoice:
    data:
      - sentences:
          - "(I'm|I am|we're|we are) [all] out of {{shop_item}}"
          - "(I|we) ran out of {{shop_item}}"
          - "(I|we) need [more] {{shop_item}}"
          - "add {{shop_item}} to [the|my] {{shop_list}} list"
          - "(I|we) (have|got) [more] {{shop_item}}"
          - "(I|we) (bought|picked up|grabbed) [more] {{shop_item}}"
          - "(I'm|I am|we're|we are) (running|getting) low on {{shop_item}}"
          - "(I'm|I am|we're|we are) almost out of {{shop_item}}"
          - "(take|remove) {{shop_item}} (off|from) [the|my] [shopping|grocery] list"
          - "(take|remove) {{shop_item}} (off|from) [the|my] {{shop_list}} list"
          - "move {{shop_item}} to [the|my] {{shop_list}} [list]"
          - "(clear|empty) [out] [the|my] {{shop_list}} list"
          - "what's on [the|my] {{shop_list}} list"
          - "what do (I|we) need [(from|at) {{shop_list}}]"
          - "do (I|we) [still] have [any] {{shop_item}}"
          - "(are|am) (we|I) out of {{shop_item}}"
          - "what's running low"
          - "what are (we|I) (running|getting) low on"
          - "(undo|take back) [that|the last] [add|one|thing]"
          - "what can (we|I) (make|cook|have) [for dinner] [tonight]"
          - "what should (we|I) (make|cook|have) [for dinner] [tonight]"
          - "(send|add|put) [the|my] {{shop_list}} list (to|in|into) [my] [kroger] cart"
          - "out of {{shop_item}}"
          - "(running|getting) low on {{shop_item}}"
          - "low on {{shop_item}}"
          - "(I'm|I am|we're|we are) (nearly|pretty much) out of {{shop_item}}"
          - "mark {{shop_item}} as (bought|purchased)"
          - "got any {{shop_item}} [left]"
          - "any {{shop_item}} left"
          - "(is|are) [the] {{shop_item}} on [the|my] list"
          - "(are|am) (we|I) (low|running low|almost out|nearly out) (on|of) {{shop_item}}"
          - "read [me] [the|my] {{shop_list}} list"
          - "read [me] [the|my] list"
          - "what do (I|we) need to (buy|get) [(from|at) [the] {{shop_list}}]"
lists:
  shop_list:
    values:
{stores}  shop_item:
    values:
{rows}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_read_naturally() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(join(&names(&["eggs", "milk", "flour"])), "eggs, milk and flour");
        assert_eq!(added("Eggs", "Fred Meyer", false, true), "Okay, added eggs to the Fred Meyer list.");
        assert_eq!(added("Eggs", "Costco", true, true), "You've already got eggs on the Costco list.");
        assert_eq!(low(Some("Eggs"), "eggs"), "Okay, marked eggs as running low.");
        assert_eq!(bought(Some("Eggs"), "eggs"), "Okay, logged eggs as bought.");
        assert_eq!(read_list("Costco", &[]), "Nothing on the Costco list.");
        assert_eq!(removed(Some(("Eggs", false)), "eggs", Some("Costco")), "I didn't find eggs on the Costco list.");
        assert_eq!(removed(Some(("Eggs", true)), "eggs", None), "Okay, took eggs off the list.");
        let moved_eggs = crate::store::Moved::Moved { name: "Eggs".into(), from: "Fred Meyer".into() };
        assert_eq!(moved(&moved_eggs, "eggs", "Costco"), "Okay, moved eggs from Fred Meyer to Costco.");
        assert_eq!(
            cleared("Costco", &names(&["Eggs", "Milk"])),
            "Okay, cleared 2 things off the Costco list. They're saved in the app as Cleared from Costco."
        );
        assert_eq!(no_store(""), "Which list? Say the store, like clear the Costco list.");
        assert_eq!(check(Some(("Eggs", "STOCKED", None)), "eggs"), "Yes, we have eggs.");
        assert_eq!(check(Some(("Eggs", "OUT", Some("Costco"))), "eggs"), "No, we're out of eggs. Already on the Costco list.");
        assert_eq!(check(Some(("Eggs", "UNKNOWN", None)), "eggs"), "Not sure. Nobody has marked eggs yet.");
        assert_eq!(check(None, "kumquats"), "I don't know kumquats yet.");
        assert_eq!(running_low(&[], &[]), "Nothing's marked as running low.");
        assert_eq!(running_low(&names(&["Rice"]), &names(&["Eggs", "Milk"])), "Running low: rice. Out of eggs and milk.");
        assert_eq!(read_list("Costco", &names(&["Eggs", "Oat Milk"])), "2 things on the Costco list: eggs and oat milk.");
        assert_eq!(undone(Some(("Oat Milk", "Costco"))), "Okay, took oat milk back off the Costco list.");
        assert_eq!(undone(None), "Nothing was added in the last ten minutes, so there's nothing to undo.");
        assert_eq!(join_or(&names(&["pancakes", "toast"])), "pancakes or toast");
    }

    #[test]
    fn sentence_file_lists_each_spoken_form_once() {
        let yaml = sentences_yaml(&["Eggs".into(), "Apple".into(), "Za'atar".into()], &["Natural Grocers".into(), "Fred Meyer".into()]);
        assert!(yaml.contains("in: \"natural grocers\"\n        out: \"Natural Grocers\""));
        assert!(yaml.contains("in: \"fred meyers\"\n        out: \"Fred Meyer\""));
        assert!(yaml.contains("in: \"shopping\""));
        assert!(yaml.contains("in: \"eggs\"\n        out: \"Eggs\""));
        assert!(yaml.contains("in: \"apples\"\n        out: \"Apple\""));
        assert!(yaml.contains("in: \"zaatar\"\n        out: \"Za'atar\""));
        assert_eq!(yaml.matches("in: \"eggs\"").count(), 1);
        assert!(yaml.contains("out of {shop_item}"));
    }

    /// AGENTS.md: a new voice sentence goes in both the Home Assistant file and this generated one.
    /// These phrasings were seen going to the cloud (2026-12-18); each must be in both.
    #[test]
    fn newer_phrasings_are_in_both_sentence_files() {
        let ha = include_str!("../ha/custom_sentences/en/kitchen.yaml");
        let generated = sentences_yaml(&[], &[]);
        for template in [
            "out of {shop_item}",
            "(running|getting) low on {shop_item}",
            "low on {shop_item}",
            "(I'm|I am|we're|we are) (nearly|pretty much) out of {shop_item}",
            "mark {shop_item} as (bought|purchased)",
            "got any {shop_item} [left]",
            "any {shop_item} left",
            "(is|are) [the] {shop_item} on [the|my] list",
            "(are|am) (we|I) (low|running low|almost out|nearly out) (on|of) {shop_item}",
            "read [me] [the|my] {shop_list} list",
            "read [me] [the|my] list",
            "what should (we|I) (make|cook|have) [for dinner] [tonight]",
        ] {
            assert!(ha.contains(template), "missing from ha/custom_sentences/en/kitchen.yaml: {template}");
            // the generated file doubles braces only inside format!, the output has single ones
            assert!(generated.contains(template), "missing from sentences_yaml: {template}");
        }
    }
}
