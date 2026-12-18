"""Tests for correct.py on real puck transcripts (Parakeet heard.jsonl, Dec 2026).

Run: python3 -m unittest ha/parakeet/test_correct.py
fixtures/vocab.json is a snapshot of the G9 vocabulary (Kitchen Brain items + stores,
HA exposed entities + areas) from 2026-12-16.
"""
import os
import unittest

from correct import Vocab, correct, sound

HERE = os.path.dirname(os.path.abspath(__file__))
V = Vocab.load(os.path.join(HERE, "fixtures", "vocab.json"), os.path.join(HERE, "corrections.txt"))


def fix(text):
    return correct(text, V)[0]


class Corrects(unittest.TestCase):
    """Near-misses heard on the puck -> the household's names."""

    CASES = [
        ("Is there any Gachu Jang left", "Is there any Gochujang left"),
        ("Is there any gotchu jeng left", "Is there any Gochujang left"),
        ("No where I've got you Jang Already on the target list", "No where I've gochujang Already on the target list"),
        ("We're running low on Gachujang", "We're running low on Gochujang"),
        ("Is there any Jang left", "Is there any gochujang left"),
        ("Add go true Jang to the list", "Add gochujang to the list"),
        ("Do we have oak milk", "Do we have Oat Milk"),
        ("Take out milk off the shopping list", "Take Oat Milk off the shopping list"),
        ("Add Kara Gold Butter to the list", "Add Kerrygold Butter to the list"),
        ("Add carigold butter to the list", "Add Kerrygold butter to the list"),
        ("Move Telemuck Cheese to the Costco list", "Move Tillamook Cheese to the Costco list"),
        ("Move Tillamook Cheese to the Cost Go list", "Move Tillamook Cheese to the Costco list"),
        ("What's on the Fred Mayer list", "What's on the Fred Meyer list"),
        ("We need more borilla spaghetti", "We need more Barilla spaghetti"),
        ("We ran out of Lacua", "We ran out of LaCroix"),
        ("Add curtain paper towels to the Costco list", "Add Kirkland paper towels to the Costco list"),
        ("Add zatar to the Target list", "Add Za'atar to the Target list"),
        ("What do we need from natural groceries", "What do we need from Natural Grocers"),
        # Kokoro / Piper audio fed to Parakeet on the G9, 2026-12-16
        ("Is there any gachujang left", "Is there any Gochujang left"),
        ("Add karigold butter to the list", "Add Kerrygold butter to the list"),
        ("What's on the Frey de Mayer list", "What's on the Fred Meyer list"),
        ("We ran out of Le Croix", "We ran out of LaCroix"),
        ("We ran out of La Corois", "We ran out of LaCroix"),
        ("Add Zayder to the target list", "Add Za'atar to the target list"),
        ("Add Zatter to the target list", "Add Za'atar to the target list"),
        ("Do we have any Zadder", "Do we have any Za'atar"),
        ("We're almost out of Tajan", "We're almost out of Tajin"),
        # said twice (puck log 2026-12-16: "Never mind Never mind" went to the cloud)
        ("Never mind Never mind", "Never mind"),
        ("Add paprika to the Costco list Add paprika to the Costco list", "Add paprika to the Costco list"),
    ]

    def test_cases(self):
        for heard, want in self.CASES:
            with self.subTest(heard=heard):
                self.assertEqual(fix(heard), want)


class LeavesAlone(unittest.TestCase):
    """Correct or unrelated speech must come through unchanged."""

    SAME = [
        # real transcripts that were right
        "What time is it",
        "Bye bye",
        "No no no",
        "Never mind",
        "Set a timer for five minutes Set a timer for ten minutes",
        "Add paprika to the Costco list",
        "Add smoked paprika to the target list",
        "Do we have any tortillas left",
        "We're out of Greek yogurt",
        "We're running low on Cheerios",
        "I bought more sriracha",
        "Take oat milk off the shopping list",
        "Add Dave's killer bread to the Trader Joe's list",
        "Add Kirkland paper towels to the Costco list",
        "We're almost out of Tajin",
        "Set a timer for five minutes",
        "Turn on the kitchen lights",
        "Turn off the library lamp",
        "Turn off the corner lamp",
        "How much time is left on the timer",
        "Cancel the timer",
        "What's the weather like",
        "What's the temperature outside",
        "What should we make for dinner tonight with chicken and rice",
        "How long do I boil an egg for a soft yolk",
        "What's a good substitute for buttermilk in pancakes",
        "Can you remind me what we decided about the weekend",
        "Is it too late to start the slow cooker for dinner",
        "Tell me something interesting about Saffron",
        "Add chicken thighs to the Costco list for this weekend",
        "Add chicken fries to the Costco list for this weekend",  # wrong, but not provably: leave it
        "Add it to the shopping list",
        "Chicken broth",
        "Correct",
        "Yes",
        "Yes we have oat milk",
        "No we're out of ketchup",
        # plurals and ordinary words near item names
        "Add black beans to the list",
        "Add green onions to the list",
        "We need more apples",
        "Do we have any bread left",
        "We need more beer",
        "Is there any coffee left",
        "Turn on the light in the office",
        "Add eggs to the Costco list",
        "Do we have any cold brew left",
        "We need gold potatoes",
        "I need to go out",
        "Get me some cash at the store",
        "You also have one carton in the pantry",
        # ambiguous near-miss (paprika or apricot?): no guess
        "Add Aprica to the Costco list",
    ]

    def test_same(self):
        for text in self.SAME:
            with self.subTest(text=text):
                self.assertEqual(fix(text), text)


class Mechanics(unittest.TestCase):
    def test_no_cue_no_fuzzy(self):
        # a general question keeps its words; only "=>" rules apply everywhere
        self.assertEqual(fix("Tell me about Telemuck"), "Tell me about Telemuck")
        self.assertEqual(fix("Tell me about Jang"), "Tell me about gochujang")

    def test_ignored_name_is_not_a_target(self):
        self.assertNotIn("Ground Me", fix("Add ground mean to the list"))

    def test_changes_reported(self):
        out, changes = correct("Is there any Gachu Jang left", V)
        self.assertEqual(changes, [("Gachu Jang", "Gochujang")])

    def test_empty_vocab_is_a_no_op(self):
        self.assertEqual(correct("Add Aprica to the list", Vocab.build([]))[0], "Add Aprica to the list")

    def test_sound_key(self):
        self.assertEqual(sound("gochujang"), sound("gachujang"))
        self.assertEqual(sound("tillamook"), sound("telemuck"))
        self.assertEqual(sound("kerrygold"), sound("carigold"))


if __name__ == "__main__":
    unittest.main()
