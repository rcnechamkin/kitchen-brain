"""Pins the corrector's behaviour on the synthetic evaluation set (eval/, see eval/README.md).

The numbers are floors and ceilings measured when the set was written (2026-12-18); a change to
correct.py may move them up, never the wrong rewrites up. `heldout` was written after the main
set's fixes were frozen and was never tuned on: its wrong rewrites are known limitations
(a "wuster sauce" heard for Worcestershire sounds like Oyster Sauce), pinned so they can't grow.

Run: python3 -m unittest test_eval   (from ha/parakeet)
"""
import unittest

import eval_corrector as ev


class Synthetic(unittest.TestCase):
    def test_main_set_has_no_wrong_or_false_rewrites(self):
        s = ev.summary(ev.evaluate(which="main"))
        self.assertEqual(s["wrong_on_confusions"], 0, s)
        self.assertEqual(s["false_rewrites"], 0, s)
        self.assertGreaterEqual(s["recall"], 0.75, s)

    def test_heldout_set(self):
        s = ev.summary(ev.evaluate(which="heldout"))
        self.assertEqual(s["false_rewrites"], 0, s)
        self.assertLessEqual(s["wrong_on_confusions"], 6, s)  # all six are one case, wuster sauce -> Oyster
        self.assertGreaterEqual(s["recall"], 0.80, s)
        self.assertGreaterEqual(s["precision"], 0.96, s)

    def test_every_vocabulary_name_said_correctly_is_left_alone(self):
        v = ev.load_vocab()
        names = [e.text for e in v.entries]
        self.assertGreater(len(names), 100)
        for frame in ("Add {} to the shopping list", "Do we have any {} left", "We ran out of {}"):
            for n in names:
                with self.subTest(frame=frame, name=n):
                    src = frame.format(n)
                    self.assertEqual(ev.correct(src, v)[0], src)


class Speed(unittest.TestCase):
    def test_memo_gives_the_same_answers_as_the_plain_match(self):
        import correct as c
        v = ev.load_vocab()
        for _, text in ev.rows("keep.tsv")[:40]:
            words = text.lower().split()
            for n in (1, 2, 3):
                for i in range(len(words) - n + 1):
                    span = [c._norm(w) for w in words[i:i + n]]
                    if all(span):
                        plain = c._match_uncached(span, v)
                        self.assertEqual(c._match(span, v), plain)
                        self.assertEqual(c._match(span, v), plain)  # second call is the cached one


if __name__ == "__main__":
    unittest.main()
