#!/usr/bin/env python3
"""Pre-render the puck's common replies into Home Assistant's TTS cache (weekly cron on the G9).

Home Assistant caches spoken audio per exact (text, language, engine, voice and audio
options). A reply that is already in the cache plays at once, so this renders the
replies the puck says most - Kitchen Brain's fixed sentences for the household's items,
the clock, timers - with the engine and voice the "Kern HQ Local" pipeline uses now.
Whole sentences only: nothing is spliced from fragments.

Read-only for household data: GET /stock, /events, /lists and Kitchen Brain's
"changes nothing" voice reads (check, running-low, list). Rendering goes through
POST /api/tts_get_url, which plays nothing.

Hit rate: Home Assistant touches a cache file's access time when it plays it. The state
from the last run (which files were warmed, and when it finished) gives, for the puck's
audio format: warmed files played since (hits) and files made on demand since (misses).

Runs inside the home-assistant container (it has aiohttp); tts-warm.sh feeds it:
stdin line 1 = HA token, line 2 = last run's state JSON (or {}), line 3 = Kitchen Brain
API key (may be empty). Writes the new state to --state-out and a short report to stdout.
"""
import argparse, asyncio, datetime as dt, hashlib, json, os, sys, time

import aiohttp

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")
KB = os.environ.get("KB_URL", "http://127.0.0.1:8600")
PIPELINE = "01m0bqrcm8j64m2zk5hckkzdp5"  # Kern HQ Local (the puck's)
CACHE_DIR = "/config/tts"
# The Voice PE puck asks for its announcement format (seen in the cache file names).
PUCK = {"preferred_format": "flac", "preferred_sample_rate": 48000,
        "preferred_sample_channels": 1, "preferred_sample_bytes": 2}
# kern-core's fixed sentences (services/kern-core/src/chat.rs) and Home Assistant's.
FIXED = [
    "I can't answer that right now. I can still add things to the shopping list, check what we have, or save a note.",
    "I can't reach the kitchen list right now, so I don't know what we have.",
    "That got cut off. Try again?",
    "OK, I won't.",
    "Sorry, I couldn't reach the kitchen list.",
    "Timer cancelled",
]


def options_hash(options):
    """Home Assistant's tts._hash_options."""
    h = hashlib.blake2s(digest_size=5)
    for k, v in sorted(options.items()):
        h.update(str(k).encode())
        h.update(str(v).encode())
    return h.hexdigest()


def cache_name(text, language, opts_hash, engine):
    """Home Assistant's file cache key (KEY_PATTERN) without the extension."""
    return f"{hashlib.sha1(text.encode()).hexdigest()}_{language.replace('_', '-')}_{opts_hash}_{engine}".lower()


def clock():
    """HassGetCurrentTime says '3:05 PM'."""
    out = []
    for h in range(24):
        for m in range(60):
            hh = 12 if h % 12 == 0 else h % 12
            out.append(f"{hh}:{m:02d} {'AM' if h < 12 else 'PM'}")
    return out


def timers():
    """HassStartTimer with minutes only (the template compares to the string "1": 1 -> '1 minutes')."""
    return [f"Timer set for {m} minutes" for m in list(range(1, 61)) + [90, 120]]


async def kitchen(s, key, top):
    """Kitchen Brain's sentences (src/voice.rs) for the stock items and the most-used ones."""
    h = {"x-api-key": key} if key else {}
    async with s.get(f"{KB}/api/v1/stock", headers=h) as r:
        stock = await r.json()
    async with s.get(f"{KB}/api/v1/lists", headers=h) as r:
        lists = await r.json()
    async with s.get(f"{KB}/api/v1/events", params={"limit": "5000"}, headers=h) as r:
        events = await r.json()
    names = {l["id"]: l["name"] for l in lists}
    main = next((l["name"] for l in lists if l.get("main")), lists[0]["name"] if lists else None)
    count = {}
    for e in events:
        count[e["name"]] = count.get(e["name"], 0) + 1
    items = {i["name"]: [names[x] for x in i.get("usualListIds") or [] if x in names] for i in stock}
    for n, _ in sorted(count.items(), key=lambda kv: -kv[1])[:top]:
        items.setdefault(n, [])
    out = []
    for name, usual in sorted(items.items()):
        n = name.lower()
        out += [f"Yes, we have {n}.", f"We're running low on {n}.", f"No, we're out of {n}.",
                f"Not sure. Nobody has marked {n} yet.", f"Okay, we have {n}.",
                f"Okay, marked {n} as running low.", f"Okay, logged {n} as bought."]
        for l in usual or ([main] if main else []):
            out += [f"Okay, added {n} to the {l} list.", f"You've already got {n} on the {l} list.",
                    f"Okay, took {n} off the {l} list."]
        # What "do we have X?" says right now (includes " Already on the Y list.").
        async with s.post(f"{KB}/api/v1/voice/check", json={"item": name}, headers=h) as r:
            if r.status == 200:
                out.append((await r.json())["speech"])
    async with s.post(f"{KB}/api/v1/voice/running-low", json={}, headers=h) as r:
        if r.status == 200:
            out.append((await r.json())["speech"])
    for l in lists:
        async with s.post(f"{KB}/api/v1/voice/list", json={"item": "", "list": l["name"]}, headers=h) as r:
            if r.status == 200:
                out.append((await r.json())["speech"])
    return out, len(items)


async def pipeline_tts(s, tok, pid):
    async with s.ws_connect(f"{HA}/api/websocket") as ws:
        await ws.receive_json()
        await ws.send_json({"type": "auth", "access_token": tok})
        if (await ws.receive_json())["type"] != "auth_ok":
            sys.exit("HA token refused")
        await ws.send_json({"id": 1, "type": "assist_pipeline/pipeline/get", "pipeline_id": pid})
        r = await ws.receive_json()
    if not r.get("success"):
        sys.exit(f"pipeline/get failed: {r.get('error')}")
    p = r["result"]
    return p["tts_engine"], p["tts_language"], p.get("tts_voice")


def hit_rate(state, opts_hash, engine):
    """Warmed files played since the last run, and files made on demand since."""
    since, warmed = state.get("warm_end"), set(state.get("files", []))
    if not since or state.get("opts_hash") != opts_hash:
        return None
    hits = misses = 0
    for f in os.listdir(CACHE_DIR):
        if f"_{opts_hash}_{engine}." not in f:
            continue
        st = os.stat(os.path.join(CACHE_DIR, f))
        if f in warmed and st.st_atime > since:
            hits += 1
        elif f not in warmed and st.st_mtime > since:
            misses += 1
    return hits, misses


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pipeline", default=PIPELINE)
    ap.add_argument("--top", type=int, default=40, help="also warm this many most-used items")
    ap.add_argument("--no-clock", action="store_true")
    ap.add_argument("--state-out", default="/tmp/tts-warm-state.json")
    ap.add_argument("--dry-run", action="store_true", help="list the sentences, render nothing")
    a = ap.parse_args()
    tok = sys.stdin.readline().strip()
    state = json.loads(sys.stdin.readline() or "{}")
    key = sys.stdin.readline().strip()

    async with aiohttp.ClientSession() as s:
        engine, language, voice = await pipeline_tts(s, tok, a.pipeline)
        options = dict(PUCK, **({"voice": voice} if voice else {}))
        oh = options_hash(options)
        before = hit_rate(state, oh, engine)

        kitchen_lines, n_items = await kitchen(s, key, a.top)
        sentences = list(dict.fromkeys(
            s_.strip() for s_ in FIXED + timers() + kitchen_lines + ([] if a.no_clock else clock()) if s_.strip()))
        if a.dry_run:
            print("\n".join(sentences))
            return

        have = set(os.listdir(CACHE_DIR))
        h = {"Authorization": f"Bearer {tok}"}
        made = cached = failed = 0
        took = []
        files = []
        for text in sentences:
            stem = cache_name(text, language, oh, engine)
            already = any(f.startswith(stem + ".") for f in have)
            t = time.monotonic()
            try:
                async with s.post(f"{HA}/api/tts_get_url", headers=h, json={
                        "engine_id": engine, "message": text, "language": language,
                        "options": options, "cache": True}) as r:
                    if r.status != 200:
                        failed += 1
                        continue
                    path = (await r.json())["path"]
                # Fetching waits for the render, so one sentence renders at a time.
                async with s.get(f"{HA}{path}", headers=h) as r:
                    await r.read()
                    ok = r.status == 200
            except aiohttp.ClientError:
                ok = False
            if not ok:
                failed += 1
                continue
            if already:
                cached += 1
            else:
                made += 1
                took.append(time.monotonic() - t)
            files.append(f"{stem}.{options['preferred_format']}")
        after = set(os.listdir(CACHE_DIR))
        files = [f for f in files if f in after]

    json.dump({"warm_end": time.time(), "opts_hash": oh, "engine": engine, "files": files}, open(a.state_out, "w"))
    size = sum(os.path.getsize(os.path.join(CACHE_DIR, f)) for f in files) / 1e6
    lines = [f"# TTS cache warm ({dt.datetime.now():%Y-%m-%d %H:%M})", "",
             f"Engine {engine}, voice {voice}, language {language}, puck format (options {oh}).",
             f"{len(sentences)} sentences ({n_items} items): {made} rendered, {cached} already cached, "
             f"{failed} failed; {len(files)} files, {size:.1f} MB."]
    if took:
        took.sort()
        lines.append(f"Render time per new sentence: median {1000 * took[len(took) // 2]:.0f} ms, "
                     f"total {sum(took):.0f} s.")
    if before is None:
        lines.append("Hit rate: no earlier run with this engine and voice to compare against.")
    else:
        hits, misses = before
        total = hits + misses
        rate = f"{100 * hits / total:.0f}%" if total else "n/a"
        lines.append(f"Since the last run: {hits} warmed replies played, {misses} other replies "
                     f"rendered on demand (hit rate {rate}, by distinct sentence).")
    print("\n".join(lines))


if __name__ == "__main__":
    asyncio.run(main())
