"""Run: python3 -I -m unittest ha/parakeet/test_heard_log.py  (from the repo root, with ha/parakeet on the path)"""
import json
import os
import stat
import tempfile
import time
import unittest

import heard_log


def row(days_ago: int, text="x"):
    t = time.strftime("%Y-%m-%dT%H:%M:%S-0800", time.localtime(time.time() - days_ago * 86400))
    return {"t": t, "audio_s": 1.0, "text": text}


class HeardLog(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.p = os.path.join(self.d, "heard.jsonl")

    def test_file_is_owner_only(self):
        heard_log.append(self.p, row(0))
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(os.stat(self.p).st_mode), 0o600)

    def test_old_and_unparseable_lines_are_dropped(self):
        for r in (row(120, "old"), row(91, "old2"), row(89, "new"), row(0, "today")):
            heard_log.append(self.p, r)
        with open(self.p, "a") as f:
            f.write("not json\n" + json.dumps({"text": "no timestamp"}) + "\n")
        dropped = heard_log.trim(self.p)
        self.assertEqual(dropped, 4)
        texts = [json.loads(l)["text"] for l in open(self.p)]
        self.assertEqual(texts, ["new", "today"])
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(os.stat(self.p).st_mode), 0o600)
        self.assertFalse(os.path.exists(self.p + ".tmp"))

    def test_a_running_server_trims_hourly_not_only_at_startup(self):
        heard_log.append(self.p, row(200, "ancient"))
        heard_log._last_trim = 0.0
        heard_log.maybe_trim(self.p, now_mono=10_000.0)
        self.assertEqual(open(self.p).read(), "")
        heard_log.append(self.p, row(200, "ancient2"))
        heard_log.maybe_trim(self.p, now_mono=10_100.0)  # 100 s later: not yet
        self.assertIn("ancient2", open(self.p).read())
        heard_log.maybe_trim(self.p, now_mono=10_000.0 + heard_log.TRIM_EVERY_S + 1)
        self.assertEqual(open(self.p).read(), "")

    def test_missing_file_is_fine(self):
        self.assertEqual(heard_log.trim(self.p), 0)


if __name__ == "__main__":
    unittest.main()
