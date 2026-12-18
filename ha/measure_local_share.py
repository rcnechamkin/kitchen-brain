"""How much of what people say does Home Assistant answer itself (local) instead of sending to Kern (cloud)?

    python3 measure_local_share.py [custom_sentences_dir ...]   (from ha/; needs hassil, pyyaml, home-assistant-intents)

Reads test_data/voice_shapes.tsv (sanitised shapes, see its header). For each sentence directory given (default: this
checkout's), prints the local share overall, for the real shapes (weighted by times heard) and for the probes, and the
phrases that still go to Kern. Phrases marked probe_must_stay_with_kern must NOT match (they answer Kern's questions).
"""
import glob
import os
import sys

import test_sentences as ts

HERE = os.path.dirname(os.path.abspath(__file__))
ITEMS = {"{item}": "oat milk", "{item2}": "eggs"}


def load(path):
    rows = []
    for line in open(path, encoding="utf-8"):
        if line.startswith("#") or not line.strip():
            continue
        w, phrase, src = line.rstrip("\n").split("\t")
        for k, v in ITEMS.items():
            phrase = phrase.replace(k, v)
        rows.append((int(w), phrase, src))
    return rows


def run(sentence_dir):
    # build() reads HERE/custom_sentences/en; point it at the directory's parent layout
    root = os.path.dirname(os.path.dirname(os.path.abspath(sentence_dir)))
    ts.HERE = root
    cache = {}
    ts.match.__defaults__ = (cache,)
    rows = load(os.path.join(HERE, "test_data", "voice_shapes.tsv"))
    out = {"real": [0, 0], "probe": [0, 0], "keep_bad": []}
    left = []
    for w, phrase, src in rows:
        intent = ts.match(phrase)[0]
        local = intent is not None
        if src == "probe_must_stay_with_kern":
            if local:
                out["keep_bad"].append(phrase)
            continue
        out[src][1] += w
        if local:
            out[src][0] += w
        else:
            left.append(phrase)
    return out, left


if __name__ == "__main__":
    dirs = sys.argv[1:] or [os.path.join(HERE, "custom_sentences", "en")]
    for d in dirs:
        out, left = run(d)
        tot = [out["real"][0] + out["probe"][0], out["real"][1] + out["probe"][1]]
        pct = lambda a: "%d/%d = %.0f%%" % (a[0], a[1], 100.0 * a[0] / max(a[1], 1))
        print(d)
        print("  real shapes (weighted by times heard):", pct(out["real"]))
        print("  probes (ASSUMED phrasings):", pct(out["probe"]))
        print("  all:", pct(tot))
        print("  must-stay-with-Kern that matched locally (want none):", out["keep_bad"])
        print("  still going to Kern:", left)
