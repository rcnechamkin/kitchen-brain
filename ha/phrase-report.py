#!/usr/bin/env python3
"""Which spoken requests go to Claude, and how often? (run on the G9, weekly by cron)

Reads Parakeet's transcript log (every request the puck heard), asks Home Assistant's
local matcher whether each one is handled by a fixed phrase - using the debug call, which
matches without running anything - and writes a ranked report. The top "Claude" lines are
the next fixed phrases to add (custom_sentences/en/*.yaml).

Runs inside the home-assistant container (it has aiohttp); phrase-report.sh feeds it:
stdin line 1 = an HA token, then Parakeet's heard.jsonl. The report goes to stdout.
"""
import argparse, asyncio, collections, datetime as dt, json, os, re, sys

import aiohttp

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")


def norm(text):
    t = re.sub(r"[^\w\s']", " ", text.lower())
    return re.sub(r"\s+", " ", t).strip()


def load(raw, days):
    since = dt.datetime.now(dt.timezone.utc) - dt.timedelta(days=days)
    rows = []
    for line in raw.splitlines():
        try:
            r = json.loads(line)
            t = dt.datetime.strptime(r["t"], "%Y-%m-%dT%H:%M:%S%z")
        except (ValueError, KeyError):
            continue
        n = norm(r.get("text", ""))
        if t >= since and len(n.split()) >= 2:  # empty or one-word = false wake / noise
            rows.append((t, n, r["text"]))
    return rows


async def classify(tok, sentences):
    async with aiohttp.ClientSession() as s, s.ws_connect(f"{HA}/api/websocket") as ws:
        await ws.receive_json()
        await ws.send_json({"type": "auth", "access_token": tok})
        if (await ws.receive_json())["type"] != "auth_ok":
            sys.exit("HA token refused")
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
        # match=false is a near-miss (a {name} wildcard swallowed the sentence): HA hands those to Claude
        out[s] = res["intent"]["name"] if res and res.get("match") else None
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--days", type=int, default=30)
    a = ap.parse_args()
    tok = sys.stdin.readline().strip()
    rows = load(sys.stdin.read(), a.days)
    count = collections.Counter(n for _, n, _ in rows)
    last = {n: t for t, n, _ in sorted(rows)}
    example = {n: raw for _, n, raw in rows}
    intents = asyncio.run(classify(tok, list(count))) if count else {}
    local = sum(c for n, c in count.items() if intents.get(n))
    total = sum(count.values())
    lines = [f"# Voice requests, last {a.days} days ({dt.date.today()})", "",
             f"{total} requests, {len(count)} different. Fixed phrases handled "
             f"{local} ({(100 * local // total) if total else 0}%); Claude got {total - local}.", "",
             "## Went to Claude (add fixed phrases for the top ones)", "",
             "| Times | Request | Last |", "|---|---|---|"]
    for n, c in count.most_common():
        if not intents.get(n):
            lines.append(f"| {c} | {example[n]} | {last[n]:%m-%d %H:%M} |")
    lines += ["", "## Handled by fixed phrases", "", "| Times | Request | Intent |", "|---|---|---|"]
    for n, c in count.most_common():
        if intents.get(n):
            lines.append(f"| {c} | {example[n]} | {intents[n]} |")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
