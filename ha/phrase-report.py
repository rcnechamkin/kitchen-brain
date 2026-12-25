#!/usr/bin/env python3
"""Which spoken requests go to Kern, and how often? (run on the G9, weekly by cron)

Reads Parakeet's transcript logs (every request the puck heard), asks Home Assistant's
local matcher whether each one is handled by a fixed phrase - using the debug call, which
matches without running anything - and writes a ranked report.

It also proposes new fixed phrases: a request that went to Kern but has the shape of an
existing kitchen/weather intent ("got any gochujang?" = KitchenCheckItem) becomes a
candidate sentence. A candidate is kept only if HA's own parser (hassil, merged with every
custom sentence file) matches the original request to that intent with the right item,
and it changes no other heard request's match. Kept candidates are written to
suggested-sentences.yaml (+ .json checks) next to the report; nothing is applied here.
The owner applies them with ha/apply-learned-phrases.sh.

Runs inside the home-assistant container (it has aiohttp, yaml and hassil); phrase-report.sh
feeds it: stdin line 1 = an HA token, optional line 2 = `KBKEY=<Kitchen Brain API key>`
(only when the server has one), then the heard.jsonl lines. Report on stdout.

Auth failures are loud: if Kitchen Brain refuses (or wants) the key the job exits 2 with an
ERROR line on stderr and writes no report, instead of a report whose suggestions are silently
empty. Kitchen Brain merely being down only costs the suggestions (the report says so).
"""
import argparse, asyncio, collections, datetime as dt, glob, json, os, re, sys

import kbauth

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")
KB = os.environ.get("KB_URL", "http://127.0.0.1:8600")
SENTENCES = "/config/custom_sentences/en"


def norm(text):
    t = re.sub(r"[^\w\s']", " ", text.lower())
    return re.sub(r"\s+", " ", t).strip()


def load_windows(path):
    """Known test runs (TTS audio played at the puck, bench runs): 'start end reason' per line."""
    out = []
    if path and os.path.exists(path):
        for line in open(path, encoding="utf-8"):
            parts = line.split("#", 1)[0].split()
            if len(parts) >= 2:
                out.append((dt.datetime.fromisoformat(parts[0]), dt.datetime.fromisoformat(parts[1])))
    return out


def load(raw, days, windows):
    since = dt.datetime.now(dt.timezone.utc) - dt.timedelta(days=days)
    rows, skipped, fixes = [], 0, collections.Counter()
    for line in raw.splitlines():
        try:
            r = json.loads(line)
            t = dt.datetime.strptime(r["t"], "%Y-%m-%dT%H:%M:%S%z")
        except (ValueError, KeyError):
            continue
        if any(a <= t <= b for a, b in windows):
            skipped += 1
            continue
        n = norm(r.get("text", ""))
        if t >= since and len(n.split()) >= 2:  # empty or one-word = false wake / noise
            rows.append((t, n, r["text"]))
            if r.get("raw"):
                fixes[(r["raw"], r["text"])] += 1
    return rows, skipped, fixes


async def classify(tok, sentences):
    import aiohttp
    async with aiohttp.ClientSession() as s, s.ws_connect(f"{HA}/api/websocket") as ws:
        await ws.receive_json()
        await ws.send_json({"type": "auth", "access_token": tok})
        if (await ws.receive_json())["type"] != "auth_ok":
            kbauth.log("Home Assistant refused the token")
            sys.exit(kbauth.EXIT_HA)
        await ws.send_json({"id": 1, "type": "conversation/agent/homeassistant/debug",
                            "sentences": sentences, "language": "en"})
        while True:
            r = await ws.receive_json()
            if r.get("id") == 1:
                break
    if not r.get("success"):
        sys.exit(f"debug call failed: {r.get('error')}")
    out = {}
    for s, res in zip(sentences, r["result"]["results"]):
        # match=false is a near-miss (a {name} wildcard swallowed the sentence): HA hands those to Kern
        out[s] = res["intent"]["name"] if res and res.get("match") else None
    return out


def kb_names(key):
    """(items, stores, problem): problem is "" or why the suggestions have nothing to work with.

    A refused key raises kbauth.KBAuthError (fatal); an unreachable server is only a problem note."""
    try:
        items = kbauth.expect_list(kbauth.get_json(f"{KB}/api/v1/items", key), "items", str)
        lists = kbauth.expect_list(kbauth.get_json(f"{KB}/api/v1/lists", key), "lists", dict)
    except kbauth.KBAuthError:
        raise
    except kbauth.KBError as e:
        kbauth.log(f"{e}; the report goes on without phrase suggestions")
        return [], [], str(e)
    return items, [l["name"] for l in lists if l.get("name")], ""


# ---------------------------------------------------------------- phrase suggestions

# Which existing intent a Kern-bound request is shaped like, by its words. First hit wins.
# (intent, needs item, cue regex)
SHAPES = [
    ("KitchenRunningLow", False, r"\b(what('s| is| are)?|anything)\b.*\b(low|running out|almost out)\b"),
    ("KitchenReadList", False, r"\b(what('s| is)|read|tell me)\b.*\b(on|from)\b.*\blist\b|\bwhat do (we|i) need\b"),
    ("KitchenCheckItem", True, r"\b(do|did|have|got|is there|are there|any)\b.*\b(have|got|any|left|some)\b|\bhow (much|many)\b"),
    ("KitchenLowItem", True, r"\b(low on|running low|almost out|getting low|running out of)\b"),
    ("KitchenBoughtItem", True, r"\b(bought|picked up|grabbed|got more|restocked)\b"),
    ("KitchenRemoveItem", True, r"\b(remove|take|cross|delete|scratch)\b.*\b(off|from)\b"),
    ("KitchenAddItem", True, r"\b(add|put|need|get|grab|pick up|buy|out of|ran out)\b"),
    ("HassGetWeather", False, r"\b(weather|temperature|temp|rain|raining|snow|cold|hot|warm|forecast|umbrella|jacket)\b"),
]


def find_names(text, names):
    """Longest household names in the text (plural-tolerant): [(start, end, name)]."""
    low = text.lower()
    found = []
    for name in sorted(names, key=len, reverse=True):
        n = name.lower()
        for m in re.finditer(r"(?<![\w'])" + re.escape(n) + r"(e?s)?(?![\w'])", low):
            if not any(a < m.end() and m.start() < b for a, b, _ in found):
                found.append((m.start(), m.end(), name))
    return sorted(found)


# Words that end an item name when growing it ("chicken fries to the ..." -> item "chicken fries").
GLUE = set("""a an the to on in at of for from off with and or my our your some any more left please
list lists is are was were do does did have has had got get need needs we i you it this that these
those weekend tonight today tomorrow again too also already all at home house pantry fridge
add put buy grab take remove move bought picked grabbed up out low running almost getting ran run
there how much many what what's whats is any still just more""".split())
ANSWER_START = {"yes", "no", "yeah", "nope", "okay", "ok", "sure", "so", "um", "uh", "well", "and", "but"}


def grow(t, a, b):
    """Extend [a, b) over neighbouring non-glue words: the item is the whole noun phrase."""
    words = [(m.start(), m.end(), m.group(0)) for m in re.finditer(r"[\w']+", t)]
    idx = [k for k, (s, e, _) in enumerate(words) if s >= a and e <= b]
    if not idx:
        return a, b
    i, j = idx[0], idx[-1]
    while i > 0 and words[i - 1][2] not in GLUE and not words[i - 1][2].startswith("{"):
        i -= 1
    while j < len(words) - 1 and words[j + 1][2] not in GLUE and not words[j + 1][2].startswith("{"):
        j += 1
    return words[i][0], words[j][1]


def shape(text, items, stores):
    """'is there any gochujang left at all' -> (intent, template, {'shop_item': 'gochujang'})"""
    t = norm(text)
    words = t.split()
    if not words or words[0] in ANSWER_START:
        return None  # an answer or a reply played back, not a request
    for intent, needs_item, cue in SHAPES:
        if not re.search(cue, t):
            continue
        slots, tpl = {}, t
        stores_found = find_names(t, stores)
        if len(stores_found) > 1:
            return None
        for a, b, _ in stores_found:
            slots["shop_list"] = t[a:b]
            tpl = tpl[:a] + "{shop_list}" + tpl[b:]
        found = find_names(tpl, items)
        if needs_item:
            if len(found) != 1:
                return None  # no item, or several: a fixed phrase can't hold it
            a, b = grow(tpl, found[0][0], found[0][1])
            slots["shop_item"] = tpl[a:b]
            tpl = tpl[:a] + "{shop_item}" + tpl[b:]
        elif found and intent != "HassGetWeather":
            return None
        if not needs_item and "{shop_list}" in tpl and intent != "KitchenReadList":
            return None
        literal = re.sub(r"\{\w+\}", "", tpl).split()
        if len(literal) < 2:
            return None  # too greedy to be a fixed phrase
        if len(literal) > (7 if slots else 5):
            return None  # long sentences are conversation, not commands
        return intent, tpl, slots
    return None


def load_sentence_dicts():
    from hassil.util import merge_dict
    import yaml
    merged = {}
    for f in sorted(glob.glob(f"{SENTENCES}/*.yaml")):
        with open(f, encoding="utf-8") as fh:
            merge_dict(merged, yaml.safe_load(fh) or {})
    return merged


def with_additions(base, additions):
    import copy
    d = copy.deepcopy(base)
    for intent, tpls in additions.items():
        d.setdefault("intents", {}).setdefault(intent, {"data": []})["data"].append({"sentences": list(tpls)})
    return d


def recognizer(d):
    from hassil import Intents, recognize
    intents = Intents.from_dict(d)

    def rec(text):
        r = recognize(text, intents)
        return (r.intent.name, {k: str(v.value).lower() for k, v in r.entities.items()}) if r else (None, {})
    return rec


def suggest(count, intents_now, items, stores, limit=12):
    try:
        base = load_sentence_dicts()
        before = recognizer(base)
    except Exception as e:  # never break the weekly report
        return [], f"suggestions skipped: {e}"
    corpus = list(count)
    cands = collections.OrderedDict()
    for n, c in count.most_common():
        if intents_now.get(n):
            continue
        s = shape(n, items, stores)
        if not s:
            continue
        intent, tpl, slots = s
        key = (intent, tpl)
        cand = cands.setdefault(key, {"intent": intent, "sentence": tpl, "times": 0, "examples": []})
        cand["times"] += c
        cand["examples"].append({"text": n, "intent": intent, "slots": slots})
    kept, notes = [], []
    base_rec = {n: before(n) for n in corpus}
    for (intent, tpl), cand in cands.items():
        try:
            rec = recognizer(with_additions(base, {intent: [tpl]}))
        except Exception as e:
            notes.append(f"`{tpl}`: does not parse ({e})")
            continue
        ok = all(rec(x["text"]) == (intent, x["slots"]) for x in cand["examples"])
        own = {x["text"] for x in cand["examples"]}
        moved = [n for n in corpus if n not in own and rec(n) != base_rec[n]]
        if ok and not moved:
            kept.append(cand)
        else:
            notes.append(f"`{tpl}` ({intent}): rejected, " + ("does not match its own request" if not ok else f"would change {len(moved)} other request(s), e.g. \"{moved[0]}\""))
    kept.sort(key=lambda c: -c["times"])
    return kept[:limit], "; ".join(notes)


def write_patch(kept, out_dir):
    """suggested-sentences.yaml (custom-sentences format) + .json (the checks the apply script runs)."""
    if not out_dir:
        return
    lines = ["# Suggested fixed phrases from the weekly voice report. NOT applied.",
             "# Review, delete lines you don't want, then on the G9 run:",
             "#   sh ~/kitchen/kitchen-brain/ha/apply-learned-phrases.sh",
             "# It validates with Home Assistant's parser, merges into custom_sentences/en/learned.yaml",
             "# and reloads conversation (rollback: the same script with --rollback).",
             'language: "en"', "intents:"]
    by_intent = collections.defaultdict(list)
    for c in kept:
        by_intent[c["intent"]].append(c)
    for intent, cs in by_intent.items():
        lines += [f"  {intent}:", "    data:", "      - sentences:"]
        for c in cs:
            ex = "; ".join(x["text"] for x in c["examples"][:3])
            lines.append(f"          - {json.dumps(c['sentence'])}  # heard {c['times']}x: {ex}")
    with open(os.path.join(out_dir, "suggested-sentences.yaml"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    with open(os.path.join(out_dir, "suggested-sentences.json"), "w", encoding="utf-8") as f:
        json.dump([{**x, "sentence": c["sentence"]} for c in kept for x in c["examples"]], f, indent=1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--days", type=int, default=30)
    ap.add_argument("--test-windows", default="/tmp/voice-test-windows.txt")
    ap.add_argument("--include-tests", action="store_true", help="also count known test runs")
    ap.add_argument("--out-dir", default="", help="where to write suggested-sentences.{yaml,json}")
    a = ap.parse_args()
    tok, key, heard = kbauth.read_token_and_key(sys.stdin)
    windows = [] if a.include_tests else load_windows(a.test_windows)
    rows, skipped, fixes = load(heard, a.days, windows)
    count = collections.Counter(n for _, n, _ in rows)
    last = {n: t for t, n, _ in sorted(rows)}
    example = {n: raw for _, n, raw in rows}
    intents = asyncio.run(classify(tok, list(count))) if count else {}
    local = sum(c for n, c in count.items() if intents.get(n))
    total = sum(count.values())
    try:
        items, stores, kb_problem = kb_names(key)
    except kbauth.KBAuthError as e:
        kbauth.die(e)
    kept, notes = suggest(count, intents, items, stores) if count else ([], "")
    if kb_problem:
        notes = f"Kitchen Brain was not reachable ({kb_problem}), so no phrase was checked." + (f" {notes}" if notes else "")
    write_patch(kept, a.out_dir)
    lines = [f"# Voice requests, last {a.days} days ({dt.date.today()})", "",
             f"{total} requests, {len(count)} different. Fixed phrases handled "
             f"{local} ({(100 * local // total) if total else 0}%); Kern got {total - local}."
             + (f" ({skipped} lines from known test runs left out.)" if skipped else ""), "",
             "## Suggested fixed phrases (not applied)", ""]
    if kept:
        lines += ["Requests that went to Kern but fit an existing intent. Each was checked with Home "
                  "Assistant's parser: it matches its request with the right item and changes no other "
                  "heard request. File: suggested-sentences.yaml; apply with `sh ~/kitchen/kitchen-brain/ha/apply-learned-phrases.sh`.", "",
                  "| Times | Intent | New sentence | Heard as |", "|---|---|---|---|"]
        for c in kept:
            lines.append(f"| {c['times']} | {c['intent']} | `{c['sentence']}` | {'; '.join(x['text'] for x in c['examples'][:3])} |")
    else:
        lines.append("None this week.")
    if notes:
        lines += ["", f"Not suggested: {notes}"]
    lines += ["", "## Went to Kern (add fixed phrases for the top ones)", "",
              "| Times | Request | Last |", "|---|---|---|"]
    for n, c in count.most_common():
        if not intents.get(n):
            lines.append(f"| {c} | {example[n]} | {last[n]:%m-%d %H:%M} |")
    lines += ["", "## Handled by fixed phrases", "", "| Times | Request | Intent |", "|---|---|---|"]
    for n, c in count.most_common():
        if intents.get(n):
            lines.append(f"| {c} | {example[n]} | {intents[n]} |")
    if fixes:
        lines += ["", "## Corrected by household words (speech-to-text)", "",
                  "| Times | Heard | Became |", "|---|---|---|"]
        for (raw, text), c in fixes.most_common():
            lines.append(f"| {c} | {raw} | {text} |")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
