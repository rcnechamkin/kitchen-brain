"""Household-vocabulary correction for Parakeet transcripts (deterministic, no model).

Parakeet hears any words, so a brand or an unusual food comes out as its nearest
English spelling: "Gachu Jang", "Telemuck cheese", "Fred Mayer", "oak milk". This
step rewrites near-misses to the household's own names before Home Assistant's
sentence matcher and Kern see the text.

Vocabulary (vocab.json, refreshed hourly by vocab-refresh.sh, re-read when it changes):
  {"phrases": [...]}  Kitchen Brain item names, store names, HA exposed entity names
                      and areas, brands from corrections.txt.
Hand-curated corrections.txt (one rule per line, '#' comments):
  heard words => household words      always applied (whole words, any case)
  + Brand Name                        extra vocabulary
  - Junk Name                         never correct *to* this (e.g. an item made by a mishearing)

Conservative on purpose. A fuzzy rewrite needs
  * a kitchen or device cue in the sentence ("list", "out of", "any ... left", "turn on" ...),
  * a span of 1-3 words that is not already a vocabulary name (plurals count as the same),
  * a close match on both a sound key and the spelling, and one best candidate (ties: no change),
  * for spans made only of common English words: either one word off in a same-length
    phrase ("oak milk" -> "oat milk") or the same sound run together ("cost go" -> "Costco").
A single common word is never fuzzily rewritten. "Common" = common_words.txt (everyday English)
plus food_words.txt (ordinary grocery words), so "pesto", "tomato paste" and "pancake mix" are
left alone instead of becoming Pasta or Panko.
A multi-word span never starts or ends on a request verb or article ("Add edamami" is not a
name), except an article glued on by the recognizer when the letters then match a name exactly
("a rugula" is Arugula). Same letters with other spacing ("cost co", "Kirk land") is safe.
Measured on the synthetic set in eval/ (eval_corrector.py): see eval/README.md.
"""
from __future__ import annotations

import json
import os
import re
import unicodedata
from dataclasses import dataclass, field

HERE = os.path.dirname(os.path.abspath(__file__))

CUE = re.compile(
    r"\b(list|lists|add|put|out of|ran out|run out|low on|need|have|got|bought|picked up|grabbed|"
    r"take|remove|move|any|left|buy|get|running|fridge|pantry|freezer|stock|turn|switch|light|lights|lamp|"
    r"costco|target|fred|natural|grocers|store|shopping|grocery)\b",
    re.I,
)
WORD = re.compile(r"[\w']+")
# A multi-word span never starts or ends on one of these ("Aprica to" is not "apricot").
EDGE_STOP = {"a", "an", "the", "to", "of", "on", "in", "at", "for", "and", "or", "is", "it", "my", "our", "some", "any", "more", "from", "off", "with",
             # request verbs ("Add edamami" is not a name), so a spelled-out item never swallows the verb
             "add", "put", "move", "take", "remove", "need", "needs", "buy", "get", "grab", "have", "got", "bought", "ran", "run",
             "we", "i", "do", "does", "did", "are", "was", "were", "be", "there", "that", "this"}


def _plain(s: str) -> str:
    """Lowercase ASCII: 'Jalapeño' -> 'jalapeno'."""
    return unicodedata.normalize("NFKD", s).encode("ascii", "ignore").decode().lower()


def _norm(s: str) -> str:
    s = _plain(s).replace("-", " ").replace("&", " and ")
    s = re.sub(r"[^a-z0-9' ]", "", s)
    return re.sub(r"\s+", " ", s).strip()


def _joined(s: str) -> str:
    return re.sub(r"[^a-z0-9]", "", _plain(s))


def _forms(w: str) -> set[str]:
    """A word and its possible singulars: 'cheeses' -> {cheeses, cheese, chees}, 'berries' -> {.., berry}."""
    out = {w}
    if len(w) > 3 and w.endswith("s") and not w.endswith("ss"):
        out.add(w[:-1])
        if w.endswith("es"):
            out.add(w[:-2])
        if w.endswith("ies"):
            out.add(w[:-3] + "y")
    return out


def _same_word(a: str, b: str) -> bool:
    return bool(_forms(a) & _forms(b))


def _phrase_forms(s: str) -> set[str]:
    """The phrase with its last word in each singular form (plurals live on the last word)."""
    words = s.split()
    if not words:
        return {s}
    return {" ".join(words[:-1] + [f]) for f in _forms(words[-1])}


def sound(word: str) -> str:
    """A small Metaphone-like key: consonant skeleton, voicing merged (d/t, b/p, g/k, v/f, z/s)."""
    w = re.sub(r"[^a-z]", "", word.lower())
    if not w:
        return ""
    for a, b in (("^kn", "n"), ("^wr", "r"), ("^gn", "n"), ("^ps", "s"), ("mb$", "m"),
                 ("tch", "X"), ("dge", "J"), ("dg", "J"), ("sch", "SK"), ("ch", "X"), ("sh", "X"),
                 ("ph", "f"), ("th", "0"), ("ck", "k"), ("gh", ""), ("wh", "w"), ("qu", "kw")):
        w = re.sub(a, b, w)
    w = re.sub(r"c(?=[eiy])", "s", w)
    w = re.sub(r"g(?=[eiy])", "J", w)
    first_vowel = w[0] in "aeiou"
    out = []
    for i, c in enumerate(w):
        c = {"c": "k", "q": "k", "g": "k", "d": "t", "b": "p", "v": "f", "z": "s", "x": "ks", "j": "J"}.get(c, c)
        if c in "aeiouyw" and c != "J":
            if i == 0 and first_vowel:
                out.append("A")
            continue
        if c == "h":
            continue
        for ch in c.upper():
            if not out or out[-1] != ch:
                out.append(ch)
    return "".join(out)


def lev(a: str, b: str) -> int:
    if a == b:
        return 0
    if len(a) < len(b):
        a, b = b, a
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def spell_sim(a: str, b: str) -> float:
    return 1.0 - lev(a, b) / max(len(a), len(b), 1)


def _load_common() -> set[str]:
    out: set[str] = set()
    for name in ("common_words.txt", "food_words.txt"):
        try:
            with open(os.path.join(HERE, name), encoding="utf-8") as f:
                out |= {w for line in f if not line.startswith("#") for w in line.split()}
        except OSError:
            pass
    return out


COMMON = _load_common()


@dataclass
class Entry:
    text: str        # canonical, as the household writes it
    norm: str        # lowercase words
    joined: str      # letters only
    sound: str       # sound key of the joined form
    words: list[str]


@dataclass
class Vocab:
    entries: list[Entry] = field(default_factory=list)
    names: set[str] = field(default_factory=set)       # normalized + singular names
    known_words: set[str] = field(default_factory=set)  # every word of every name
    rules: list[tuple[re.Pattern, str]] = field(default_factory=list)
    protected: set[str] = field(default_factory=set)    # COMMON + known_words
    memo: dict = field(default_factory=dict)             # span -> match, valid for this vocabulary only

    @classmethod
    def build(cls, phrases: list[str], corrections: str = "") -> "Vocab":
        extra, ignore, rules = [], set(), []
        for line in corrections.splitlines():
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            if "=>" in line:
                heard, say = (p.strip() for p in line.split("=>", 1))
                if heard and say:
                    rules.append((re.compile(r"(?<![\w'])" + r"\s+".join(map(re.escape, heard.split())) + r"(?![\w'])", re.I), say))
            elif line.startswith("+"):
                extra.append(line[1:].strip())
            elif line.startswith("-"):
                ignore.add(_norm(line[1:]))
        v = cls(rules=rules)
        seen = set()
        for p in list(phrases) + extra:
            n = _norm(p)
            if not n or n in ignore or n in seen or len(n.split()) > 4:
                continue
            seen.add(n)
            j = _joined(n)
            v.entries.append(Entry(p.strip(), n, j, sound(j), n.split()))
            v.names.update(_phrase_forms(n))
            for w in n.split():
                v.known_words.update(_forms(w))
        v.protected = COMMON | v.known_words
        return v

    @classmethod
    def load(cls, vocab_path: str, corrections_path: str) -> "Vocab":
        phrases: list[str] = []
        try:
            with open(vocab_path, encoding="utf-8") as f:
                phrases = json.load(f).get("phrases", [])
        except (OSError, ValueError):
            pass
        text = ""
        try:
            with open(corrections_path, encoding="utf-8") as f:
                text = f.read()
        except OSError:
            pass
        return cls.build(phrases, text)


def _match(span_words: list[str], v: Vocab) -> tuple[float, Entry] | None:
    """Memoized per vocabulary (a new Vocab is built whenever vocab.json changes): the household says
    the same few requests again and again."""
    key = " ".join(span_words)
    if key in v.memo:
        return v.memo[key]
    if len(v.memo) > 20000:
        v.memo.clear()
    v.memo[key] = out = _match_uncached(span_words, v)
    return out


def _match_uncached(span_words: list[str], v: Vocab) -> tuple[float, Entry] | None:
    span = " ".join(span_words)
    if _phrase_forms(span) & v.names:
        return None  # already a household name
    j = _joined(span)
    if len(j) < (5 if len(span_words) == 1 else 4):
        return None
    if len(span_words) > 1 and (span_words[0] in EDGE_STOP or span_words[-1] in EDGE_STOP):
        glued_article = span_words[0] in ("a", "an") and span_words[-1] not in EDGE_STOP
        if not (glued_article and any(e.joined == j for e in v.entries)):
            return None
    s = sound(j)
    all_common = all(_forms(w) & v.protected for w in span_words)
    if len(span_words) == 1 and all_common:
        return None
    best: list[tuple[float, Entry]] = []
    for e in v.entries:
        if abs(len(e.words) - len(span_words)) > 1 or (j != e.joined and _same_word(j, e.joined)):
            continue  # (same letters, other spacing, is the safe "cost co" case below)
        if len(span_words) == 1 and len(e.words) > 1:
            continue  # one heard word never grows into a longer name
        if e.joined == j:  # same letters, different spacing ("cost co"): safe
            score = 2.0
        elif all_common:
            score = 0.0
            if len(e.words) == len(span_words) >= 2:
                diff = [(a, b) for a, b in zip(span_words, e.words) if a != b]
                if len(diff) == 1:
                    a, b = diff[0]
                    near = min(lev(x, y) for x in _forms(a) for y in _forms(b))
                    if len(a) >= 3 and near <= 1 and lev(sound(a), sound(b)) <= 1 and not _same_word(a, b):
                        score = 1.0
            elif len(e.words) == 1 and len(span_words) == 2 and s == e.sound and spell_sim(j, e.joined) >= 0.8 and len(j) >= 5:
                score = 1.0
        else:
            # Same outcome as scoring every entry by spelling first, but the cheap sound-key test
            # runs first: most entries are nowhere near, and the spelling distance (the costly
            # part, ~90% of the time) is only worked out for the few that are.
            if s == e.sound:
                near_sound = 0
            elif abs(len(s) - len(e.sound)) <= 1:
                near_sound = lev(s, e.sound)
            else:
                near_sound = 2
            if near_sound > 1:
                score = 0.0
            else:
                sp = spell_sim(j, e.joined)
                if near_sound == 0 and len(s) >= 3 and (sp >= 0.5 or (len(s) >= 4 and sp >= 0.4)):
                    score = 1.0 + sp
                elif len(e.sound) >= 3 and sp >= 0.75:
                    score = 0.5 + sp
                else:
                    score = 0.0
        if score > 0:
            best.append((score, e))
    if not best:
        return None
    best.sort(key=lambda t: -t[0])
    if len(best) > 1 and best[1][0] == best[0][0] and best[1][1].norm != best[0][1].norm:
        return None  # two equally good names: don't guess
    return best[0]


def collapse_repeat(text: str) -> str:
    """"Never mind Never mind" -> "Never mind": the recognizer sometimes says a short request twice
    (or the speaker did). Only a whole utterance that is one phrase of two or more words said
    exactly twice; "bye bye", "no no no" and anything longer or different are left alone."""
    toks = [(m.start(), m.end(), m.group(0).lower()) for m in WORD.finditer(text)]
    n = len(toks)
    if n < 4 or n % 2 or any(c.isalnum() for c in text[:toks[0][0]]):
        return text
    half = n // 2
    if [t[2] for t in toks[:half]] != [t[2] for t in toks[half:]]:
        return text
    return text[:toks[half - 1][1]]


def correct(text: str, v: Vocab) -> tuple[str, list[tuple[str, str]]]:
    """Returns (corrected text, [(heard, replaced with)])."""
    changes: list[tuple[str, str]] = []
    once = collapse_repeat(text)
    if once != text:
        changes.append((text, once))
        text = once
    if v.entries and CUE.search(text):
        text = _fuzzy(text, v, changes)
    for pat, say in v.rules:
        def sub(m, say=say):
            changes.append((m.group(0), say))
            return say
        text = pat.sub(sub, text)
    return text, changes


def _fuzzy(text: str, v: Vocab, changes: list[tuple[str, str]]) -> str:
    toks = [(m.start(), m.end(), m.group(0)) for m in WORD.finditer(text)]
    low = [_norm(t[2]) for t in toks]
    taken = [False] * len(toks)
    picks = []
    for n in (3, 2, 1):
        for i in range(len(toks) - n + 1):
            if any(taken[i:i + n]):
                continue
            words = low[i:i + n]
            if not all(words):
                continue
            m = _match(words, v)
            if m:
                picks.append((i, n, m[1]))
                for k in range(i, i + n):
                    taken[k] = True
    for i, n, e in sorted(picks, key=lambda p: -p[0]):
        start, end = toks[i][0], toks[i + n - 1][1]
        changes.append((text[start:end], e.text))
        text = text[:start] + e.text + text[end:]
    return text


if __name__ == "__main__":
    import sys
    voc = Vocab.load(sys.argv[1], sys.argv[2])
    for line in sys.argv[3:] or sys.stdin.read().splitlines():
        out, ch = correct(line, voc)
        print(f"{line!r} -> {out!r} {ch if ch else ''}")
