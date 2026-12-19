"""HA sentence tests: the custom sentences (ha/custom_sentences/en/*.yaml) merged with Home
Assistant's built-in English intents, matched with hassil exactly as HA's local matcher does.

Needs `hassil`, `pyyaml` and `home-assistant-intents` (both are inside the home-assistant
container; on a PC use a throwaway venv). Skipped when they are missing.

    python3 -m unittest test_sentences -v        (from ha/)

Why: a request that HA matches locally takes ~10 ms; one it doesn't goes to Kern (1-5 s, a cloud
call). Each NEW phrase below was seen going to the cloud on 2026-12-18 (the live matcher's debug
call said no match). The negative tests pin the rules in AGENTS.md: a spoken question never
changes stock, and "cancel that" / "yes" / "no" stay with Kern (they answer Kern's questions).
"""
import glob
import os
import unittest

try:
    import yaml
    from hassil import Intents, recognize
    from hassil.intents import TextSlotList
    from hassil.util import merge_dict
    import home_assistant_intents
    HAVE = True
except ImportError:  # pragma: no cover
    HAVE = False

HERE = os.path.dirname(os.path.abspath(__file__))

# Synthetic device and area names (HA fills {name}/{area} at runtime from what's exposed).
NAMES = ["Kitchen Lights", "Library Lamp", "Corner Lamp", "Desk Light", "Porch Light"]
AREAS = ["Kitchen", "Library", "Bedroom", "Garage", "Office"]


def build():
    """(custom intents, built-in intents, slot lists). HA's default agent tries the household's custom
    sentences first and the built-in ones after (seen live: "add X to the shopping list" is ours, not
    HA's own shopping-list intent)."""
    merged = {}
    for f in sorted(glob.glob(os.path.join(HERE, "custom_sentences", "en", "*.yaml"))):
        with open(f, encoding="utf-8") as fh:
            merge_dict(merged, yaml.safe_load(fh) or {})
    custom = Intents.from_dict(merged)
    builtin = Intents.from_dict(home_assistant_intents.get_intents("en"))
    lists = {"name": TextSlotList.from_strings(NAMES), "area": TextSlotList.from_strings(AREAS),
             "floor": TextSlotList.from_strings(["Upstairs"])}
    return custom, builtin, lists


def match(text, _cache={}):
    if "x" not in _cache:
        _cache["x"] = build()
    custom, builtin, lists = _cache["x"]
    r = recognize(text, custom, slot_lists=lists) or recognize(text, builtin, slot_lists=lists)
    if not r:
        return None, {}
    return r.intent.name, {k: str(v.value).lower() for k, v in r.entities.items() if k in ("shop_item", "shop_list", "purpose", "strict")}


@unittest.skipUnless(HAVE, "needs hassil, pyyaml, home-assistant-intents")
class NewPhrases(unittest.TestCase):
    CASES = [
        # (heard, intent, slots)
        ("got any oat milk", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("got any oat milk left", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("any oat milk left", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("are we low on oat milk", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("are we running low on oat milk", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("are we almost out of oat milk", "KitchenCheckItem", {"shop_item": "oat milk"}),
        ("out of oat milk", "KitchenAddItem", {"shop_item": "oat milk"}),
        ("running low on oat milk", "KitchenLowItem", {"shop_item": "oat milk"}),
        ("low on oat milk", "KitchenLowItem", {"shop_item": "oat milk"}),
        ("we're nearly out of oat milk", "KitchenLowItem", {"shop_item": "oat milk"}),
        ("mark oat milk as bought", "KitchenBoughtItem", {"shop_item": "oat milk"}),
        ("add chicken thighs to the costco list for this weekend", "KitchenAddItem",
         {"shop_item": "chicken thighs", "shop_list": "costco", "purpose": "this weekend"}),
        ("put eggs on the list for tomorrow", "KitchenAddItem", {"shop_item": "eggs", "purpose": "tomorrow"}),
        ("read me the shopping list", "KitchenReadList", {"shop_list": "shopping"}),
        ("read the costco list", "KitchenReadList", {"shop_list": "costco"}),
        ("read me the list", "KitchenReadList", {}),
        ("what do we need to buy", "KitchenReadList", {}),
        ("what do we need to get from costco", "KitchenReadList", {"shop_list": "costco"}),
        ("what should we make for dinner", "KitchenWhatCanWeMake", {}),
        ("how's the weather", "HassGetWeather", {}),
        ("is it raining", "HassGetWeather", {}),
        ("is it snowing outside", "HassGetWeather", {}),
        ("do i need an umbrella", "HassGetWeather", {}),
        ("what day is it", "HassGetCurrentDate", {}),
        ("what day of the week is it today", "HassGetCurrentDate", {}),
        ("what timers do I have", "HassTimerStatus", {}),
        ("do we have any timers running", "HassTimerStatus", {}),
        ("forget it", "HassNevermind", {}),
        ("never mind", "HassNevermind", {}),
    ]

    def test_new_phrases_match_locally(self):
        for text, intent, slots in self.CASES:
            with self.subTest(text=text):
                got_intent, got_slots = match(text)
                self.assertEqual(got_intent, intent)
                for k, v in slots.items():
                    self.assertEqual(got_slots.get(k), v)

    def test_questions_never_use_a_stock_changing_intent(self):
        """"are we low on X" asks; it must not be KitchenLowItem (which marks X low)."""
        for text in ("are we low on eggs", "are we running low on eggs", "are we almost out of eggs", "got any eggs",
                     "any eggs left", "do we have any eggs"):
            with self.subTest(text=text):
                self.assertEqual(match(text)[0], "KitchenCheckItem")


@unittest.skipUnless(HAVE, "needs hassil, pyyaml, home-assistant-intents")
class Unchanged(unittest.TestCase):
    """Phrases that already worked keep their intent, and the ones Kern must keep still don't match."""

    SAME = [
        ("add oat milk to the shopping list", "KitchenAddItem"),
        ("add oat milk to the costco list", "KitchenAddItem"),
        ("we're out of oat milk", "KitchenAddItem"),
        ("we need oat milk", "KitchenAddItem"),
        ("we're running low on oat milk", "KitchenLowItem"),
        ("we have oat milk", "KitchenHaveItem"),
        ("i bought more oat milk", "KitchenBoughtItem"),
        ("take oat milk off the list", "KitchenRemoveItem"),
        ("move oat milk to the costco list", "KitchenMoveItem"),
        ("clear the costco list", "KitchenClearList"),
        ("what's on the costco list", "KitchenReadList"),
        ("what do we need from costco", "KitchenReadList"),
        ("what do we need", "KitchenReadList"),
        ("what are we running low on", "KitchenRunningLow"),
        ("what are we out of", "KitchenRunningLow"),
        ("do we have any oat milk", "KitchenCheckItem"),
        ("undo that", "KitchenUndo"),
        ("what's for dinner", "KitchenWhatCanWeMake"),
        ("what time is it", "HassGetCurrentTime"),
        ("what's the date", "HassGetCurrentDate"),
        ("what's the weather", "HassGetWeather"),
        ("what's the temperature outside", "HassGetWeather"),
        ("set a timer for ten minutes", "HassStartTimer"),
        ("add five minutes to the timer", "HassIncreaseTimer"),
        ("how long is left on the timer", "HassTimerStatus"),
        ("cancel the timer", "HassCancelTimer"),
        ("turn on the kitchen lights", "HassTurnOn"),
        ("turn off the library lamp", "HassTurnOff"),
        ("never mind", "HassNevermind"),
    ]
    STAY_WITH_KERN = ["yes", "no", "correct", "cancel that", "scratch that", "stop", "cancel", "thanks", "what's the weather tomorrow",
                      "will it rain today", "what's the forecast", "how many ounces are in a pound", "tell me a joke",
                      "what should we make for dinner tonight with chicken and rice", "add a reminder to buy a gift",
                      "remind me to call the dentist"]

    def test_existing_phrases_keep_their_intent(self):
        for text, intent in self.SAME:
            with self.subTest(text=text):
                self.assertEqual(match(text)[0], intent)

    def test_conversation_stays_with_kern(self):
        for text in self.STAY_WITH_KERN:
            with self.subTest(text=text):
                self.assertIsNone(match(text)[0])

    # The short templates ("out of {shop_item}", "we need {shop_item}") are anchored at the start of the sentence, so
    # speech that merely contains those words, or has no item after them, is not for the kitchen.
    NOT_KITCHEN = ["get out of the car", "we drove out of town", "the stove is low on the shelf", "running low on", "low on", "out of", "was it out of stock"]

    def test_short_templates_need_to_start_the_sentence_and_name_an_item(self):
        for text in self.NOT_KITCHEN:
            with self.subTest(text=text):
                intent = match(text)[0]
                self.assertFalse(intent and intent.startswith("Kitchen"), f"{text!r} matched {intent}")

@unittest.skipUnless(HAVE, "needs hassil, pyyaml, home-assistant-intents")
class WildcardDefect(unittest.TestCase):
    """(Closed-list branch: shop_item is now the catalog, so this class mostly pins what STILL matches; the talk below
    no longer matches at all, see ClosedItemList.) Sprint 1 left a defect: {shop_item} was a wildcard, so ordinary talk that STARTS with a short template
    ("out of curiosity ...", "we need to talk") matches and used to add an item named "curiosity". HA cannot
    refuse a wildcard, so the short, list-less add templates carry strict: "yes" and Kitchen Brain adds only an item
    it already knows (tests/api.rs strict_voice_add_never_creates_an_item). The explicit forms stay unrestricted."""

    TALK = ["out of curiosity", "out of curiosity what is the weather", "we need to talk", "we need to leave soon", "i'm out of time",
            "i ran out of patience", "we're all out of ideas", "out of nowhere"]
    # Real phrasings that must keep working, with what they mean. (heard, intent, item, strict)
    REAL = [
        ("out of oat milk", "KitchenAddItem", "oat milk", "yes"),
        ("we're out of oat milk", "KitchenAddItem", "oat milk", "yes"),
        ("we need eggs", "KitchenAddItem", "eggs", "yes"),
        ("add oat milk to the list", "KitchenAddItem", "oat milk", None),
        ("put oat milk on the list", "KitchenAddItem", "oat milk", None),
        ("is the oat milk on the list", "KitchenCheckItem", "oat milk", None),
        ("are eggs on the list", "KitchenCheckItem", "eggs", None),
        ("low on oat milk", "KitchenLowItem", "oat milk", None),
        ("never mind never mind", "HassNevermind", None, None),
    ]

    def test_talk_is_marked_strict_never_plain(self):
        for text in self.TALK:
            with self.subTest(text=text):
                intent, slots = match(text)
                if intent == "KitchenAddItem":
                    self.assertEqual(slots.get("strict"), "yes", f"{text!r} would create an item")
                else:
                    self.assertFalse(intent and intent.startswith("Kitchen"), f"{text!r} matched {intent}")

    def test_real_phrasings_keep_working(self):
        for text, intent, item, strict in self.REAL:
            with self.subTest(text=text):
                got_intent, slots = match(text)
                self.assertEqual(got_intent, intent)
                self.assertEqual(slots.get("shop_item"), item)
                self.assertEqual(slots.get("strict"), strict)

    def test_every_add_template_without_a_list_word_is_strict(self):
        """Structural guard: any KitchenAddItem data block whose sentences have no 'list' word must set strict."""
        for f in glob.glob(os.path.join(HERE, "custom_sentences", "en", "*.yaml")):
            with open(f, encoding="utf-8") as fh:
                doc = yaml.safe_load(fh) or {}
            for block in doc.get("intents", {}).get("KitchenAddItem", {}).get("data", []):
                for s in block["sentences"]:
                    if " list" not in s:
                        self.assertEqual((block.get("slots") or {}).get("strict"), "yes", s)


@unittest.skipUnless(HAVE, "needs hassil, pyyaml, home-assistant-intents")
class ClosedItemList(unittest.TestCase):
    """Sprint 3 WS2 (proposal, owner decision pending: docs/ha-closed-item-list.md). {shop_item} is the household's
    catalog, not a wildcard. Statements that merely contain a kitchen template no longer match, so Kern sees them."""

    NOT_KITCHEN_ANY_MORE = ["we got a new puppy", "we have guests tonight", "i need a vacation", "we're out of time", "i'm low on energy",
                            "do we have any plans tonight", "got any ideas for dinner", "are we out of ideas", "do we have any plans this weekend",
                            "do we have a dentist appointment tomorrow", "do we have time to cook before six", "do we have dune",
                            "add call the dentist to my to-do list"]

    def test_statements_and_other_domains_are_no_longer_hijacked(self):
        for text in self.NOT_KITCHEN_ANY_MORE:
            with self.subTest(text=text):
                intent = match(text)[0]
                self.assertFalse(intent and intent.startswith("Kitchen"), f"{text!r} matched {intent}")

    def test_known_items_still_match_every_kitchen_intent(self):
        for text, intent in [("add oat milk to the list", "KitchenAddItem"), ("we're out of eggs", "KitchenAddItem"), ("do we have any rice left", "KitchenCheckItem"),
                             ("we're running low on coffee", "KitchenLowItem"), ("take eggs off the list", "KitchenRemoveItem"),
                             ("add chicken thighs to the costco list for this weekend", "KitchenAddItem"), ("i just bought milk", "KitchenBoughtItem")]:
            with self.subTest(text=text):
                self.assertEqual(match(text)[0], intent)

    def test_known_side_effect_multi_item_phrases_leave_the_kitchen(self):
        """DOCUMENTED RISK, not a wish. With a wildcard "eggs and milk" was ONE slot and Kitchen Brain split it. With a closed
        list it is not an item, so: "add eggs and milk to the list" falls to Home Assistant's BUILT-IN shopping-list intent
        (an item named "eggs and milk" on HA's own list, not Kitchen Brain's), and the other phrasings go to Kern. The owner
        decides (docs/ha-closed-item-list.md); until then the live wildcard stays."""
        self.assertEqual(match("add eggs and milk to the list")[0], "HassShoppingListAddItem")
        self.assertIsNone(match("add eggs and milk to the costco list")[0])
        self.assertIsNone(match("i ran out of eggs and milk")[0])


if __name__ == "__main__":
    unittest.main()
