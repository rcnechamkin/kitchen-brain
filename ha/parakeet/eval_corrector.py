#!/usr/bin/env python3
"""Score correct.py on the synthetic evaluation set (eval/). See eval/README.md.

    python3 eval_corrector.py            summary
    python3 eval_corrector.py --show     also every miss and every wrong rewrite
    python3 eval_corrector.py --json     machine-readable summary

Importable: `evaluate()` returns the counts the unit test (test_eval.py) pins.
"""
import argparse
import json
import os

from correct import Vocab, correct

HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.join(HERE, "eval")

# Request shapes a confusion is framed in. {} is the heard phrase; {c} the expected canonical one.
FRAMES = [
    "Add {} to the shopping list",
    "Do we have any {} left",
    "We're running low on {}",
    "Move {} to the Costco list",
    "We ran out of {}",
    "Take {} off the list",
]


def load_vocab(corrections="corrections.txt"):
    return Vocab.load(os.path.join(EVAL, "vocab_synth.json"), os.path.join(HERE, corrections))


SETS = {"main": ("confusions.tsv", "keep.tsv"), "heldout": ("heldout_confusions.tsv", "heldout_keep.tsv")}


def rows(name):
    with open(os.path.join(EVAL, name), encoding="utf-8") as f:
        return [l.rstrip("\n").split("\t") for l in f if l.strip() and not l.startswith("#")]


def evaluate(vocab=None, which="main"):
    v = vocab or load_vocab()
    conf_file, keep_file = SETS[which]
    res = {"fixed": [], "missed": [], "wrong": [], "kept": [], "false_rewrite": []}
    for heard, canon in rows(conf_file):
        for fr in FRAMES:
            src, want = fr.format(heard), fr.format(canon)
            got = correct(src, v)[0]
            kind = "fixed" if got.lower() == want.lower() else ("missed" if got == src else "wrong")
            res[kind].append((src, want, got))
    for group, text in rows(keep_file):
        got = correct(text, v)[0]
        res["kept" if got == text else "false_rewrite"].append((f"[{group}] {text}", text, got))
    return res


def summary(res):
    fixed, missed, wrong, false = (len(res[k]) for k in ("fixed", "missed", "wrong", "false_rewrite"))
    cases = fixed + missed + wrong
    bad = wrong + false
    return {
        "confusion_cases": cases, "fixed": fixed, "missed": missed, "wrong_on_confusions": wrong,
        "keep_cases": len(res["kept"]) + false, "false_rewrites": false,
        "precision": round(fixed / (fixed + bad), 4) if fixed + bad else 1.0,
        "recall": round(fixed / cases, 4) if cases else 1.0,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--show", action="store_true")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--set", choices=sorted(SETS), default="main", help="heldout = written after the corrector was frozen")
    ap.add_argument("--correct-from", help="directory with another correct.py (+ word lists) to score instead, for before/after")
    a = ap.parse_args()
    if a.correct_from:
        import importlib.util
        spec = importlib.util.spec_from_file_location("correct", os.path.join(a.correct_from, "correct.py"))
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        globals().update(Vocab=mod.Vocab, correct=mod.correct)
    res = evaluate(which=a.set)
    s = summary(res)
    if a.json:
        print(json.dumps(s))
        return
    print(f"confusion cases {s['confusion_cases']}: fixed {s['fixed']}, missed {s['missed']}, wrong rewrite {s['wrong_on_confusions']}")
    print(f"keep cases {s['keep_cases']}: false rewrites {s['false_rewrites']}")
    print(f"precision {s['precision']:.3f}  recall {s['recall']:.3f}")
    if a.show:
        for k in ("wrong", "false_rewrite", "missed"):
            for src, want, got in res[k]:
                print(f"{k:14} {src!r} -> {got!r}" + (f" (wanted {want!r})" if k != "false_rewrite" else ""))


if __name__ == "__main__":
    main()
