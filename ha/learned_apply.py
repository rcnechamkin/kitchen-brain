#!/usr/bin/env python3
"""Merge suggested phrases into custom_sentences/en/learned.yaml, check, reload (in the HA container).

  learned_apply.py check  SUGGESTED.yaml CHECKS.json    parse with HA's hassil, merged with every
                                                        custom sentence file; each check must match
  learned_apply.py apply  SUGGESTED.yaml CHECKS.json    check, back up learned.yaml, merge, reload
                                                        conversation, verify through HA's matcher;
                                                        restores the backup if HA disagrees
  learned_apply.py rollback                             restore the last backup and reload
stdin: an HA token (apply/rollback). Backups: /config/custom_sentences/learned.yaml.bak-<time>
(outside en/, so HA never loads them).
"""
import asyncio, copy, glob, json, os, shutil, sys, time

import aiohttp
import yaml
from hassil import Intents, recognize
from hassil.util import merge_dict

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")
DIR = "/config/custom_sentences/en"
LEARNED = f"{DIR}/learned.yaml"
BAKDIR = "/config/custom_sentences"


def merged(extra=None, skip=None):
    d = {}
    for f in sorted(glob.glob(f"{DIR}/*.yaml")):
        if f != skip:
            merge_dict(d, yaml.safe_load(open(f, encoding="utf-8")) or {})
    if extra:
        merge_dict(d, copy.deepcopy(extra))
    return d


def check(new, checks):
    intents = Intents.from_dict(merged(new))
    bad = []
    for c in checks:
        r = recognize(c["text"], intents)
        got = (r.intent.name, {k: str(v.value).lower() for k, v in r.entities.items()}) if r else (None, {})
        if got != (c["intent"], c["slots"]):
            bad.append(f"{c['text']!r}: want {c['intent']} {c['slots']}, got {got[0]} {got[1]}")
    return bad


async def ws(tok, msgs):
    out = []
    async with aiohttp.ClientSession() as s, s.ws_connect(f"{HA}/api/websocket") as w:
        await w.receive_json()
        await w.send_json({"type": "auth", "access_token": tok})
        if (await w.receive_json())["type"] != "auth_ok":
            sys.exit("HA token refused")
        for i, m in enumerate(msgs, 1):
            await w.send_json({"id": i, **m})
            while True:
                r = await w.receive_json()
                if r.get("id") == i:
                    break
            if not r.get("success"):
                sys.exit(f"HA refused {m['type']}: {r.get('error')}")
            out.append(r.get("result"))
    return out


def reload(tok):
    asyncio.run(ws(tok, [{"type": "call_service", "domain": "conversation", "service": "reload", "service_data": {}}]))


def ha_check(tok, checks):
    res = asyncio.run(ws(tok, [{"type": "conversation/agent/homeassistant/debug", "language": "en",
                                "sentences": [c["text"] for c in checks]}]))[0]["results"]
    return [f"{c['text']!r}: HA matched {(r or {}).get('intent', {}).get('name')}"
            for c, r in zip(checks, res) if not (r and r.get("match") and r["intent"]["name"] == c["intent"])]


def main():
    cmd = sys.argv[1]
    if cmd == "rollback":
        tok = sys.stdin.readline().strip()
        baks = sorted(glob.glob(f"{BAKDIR}/learned.yaml.bak-*"))
        if not baks:
            sys.exit("no backup")
        if os.path.getsize(baks[-1]) == 0:
            os.remove(LEARNED) if os.path.exists(LEARNED) else None
        else:
            shutil.copy2(baks[-1], LEARNED)
        reload(tok)
        print(f"restored {baks[-1]} and reloaded")
        return
    new = yaml.safe_load(open(sys.argv[2], encoding="utf-8")) or {}
    checks = json.load(open(sys.argv[3], encoding="utf-8"))
    if not (new.get("intents")):
        sys.exit("nothing to apply")
    present = {t for i in new["intents"].values() for b in i.get("data", []) for t in b.get("sentences", [])}
    checks = [c for c in checks if c.get("sentence", "") in present]  # lines the owner deleted drop their checks
    bad = check(new, checks)
    if bad:
        sys.exit("hassil check failed:\n  " + "\n  ".join(bad))
    print(f"hassil: {len(checks)} checks pass")
    if cmd == "check":
        return
    tok = sys.stdin.readline().strip()
    old = yaml.safe_load(open(LEARNED, encoding="utf-8")) if os.path.exists(LEARNED) else None
    bak = f"{BAKDIR}/learned.yaml.bak-{time.strftime('%Y%m%d-%H%M%S')}"
    if old is None:
        open(bak, "w").close()  # empty backup = "there was no learned.yaml"
    else:
        shutil.copy2(LEARNED, bak)
    out = old or {"language": "en", "intents": {}}
    merge_dict(out, new)
    for intent in out["intents"].values():  # merge_dict appends data blocks; drop exact duplicates
        seen, data = set(), []
        for block in intent.get("data", []):
            key = json.dumps(block, sort_keys=True)
            if key not in seen:
                seen.add(key)
                data.append(block)
        intent["data"] = data
    with open(LEARNED, "w", encoding="utf-8") as f:
        f.write("# Fixed phrases learned from the puck's requests (ha/phrase-report.py suggestions,\n"
                "# applied by ha/apply-learned-phrases.sh after the owner's OK).\n")
        yaml.safe_dump(out, f, sort_keys=False, allow_unicode=True)
    reload(tok)
    bad = ha_check(tok, checks)
    if bad:
        if os.path.getsize(bak) == 0:
            os.remove(LEARNED)
        else:
            shutil.copy2(bak, LEARNED)
        reload(tok)
        sys.exit("HA disagreed, restored the previous file:\n  " + "\n  ".join(bad))
    print(f"applied to {LEARNED} (backup {bak}); HA matches all {len(checks)} requests")


if __name__ == "__main__":
    main()
