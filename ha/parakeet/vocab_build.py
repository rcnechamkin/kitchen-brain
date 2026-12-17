#!/usr/bin/env python3
"""Builds the puck's correction vocabulary (vocab.json) from the household's own names.

Runs inside the home-assistant container (it has aiohttp and reaches both services on
127.0.0.1); vocab-refresh.sh feeds it an HA token on stdin and writes stdout to
~/parakeet-fix/data/vocab.json. Read-only: GETs and HA registry list calls only.

Sources: Kitchen Brain item names (/api/v1/items) and stores (/api/v1/lists), and Home
Assistant entities exposed to Assist (their names and aliases) plus area names/aliases.
"""
import asyncio, json, os, sys

import aiohttp

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")
KB = os.environ.get("KB_URL", "http://127.0.0.1:8600")


async def ws_call(ws, n, msg):
    await ws.send_json({"id": n, **msg})
    while True:
        r = await ws.receive_json()
        if r.get("id") == n:
            return r.get("result") if r.get("success") else None


async def main():
    tok = sys.stdin.readline().strip()
    phrases, sources = set(), {}
    async with aiohttp.ClientSession() as s:
        try:
            async with s.get(f"{KB}/api/v1/items", timeout=10) as r:
                items = await r.json()
            async with s.get(f"{KB}/api/v1/lists", timeout=10) as r:
                stores = [l["name"] for l in await r.json()]
            phrases.update(items)
            phrases.update(stores)
            sources["kb_items"], sources["kb_stores"] = len(items), len(stores)
        except Exception as e:  # KB down: keep going, the old file stays if we fail overall
            sources["kb_error"] = str(e)[:200]
        async with s.ws_connect(f"{HA}/api/websocket") as ws:
            await ws.receive_json()
            await ws.send_json({"type": "auth", "access_token": tok})
            if (await ws.receive_json())["type"] != "auth_ok":
                sys.exit("HA token refused")
            exposed = (await ws_call(ws, 1, {"type": "homeassistant/expose_entity/list"}) or {}).get("exposed_entities", {})
            ents = await ws_call(ws, 2, {"type": "config/entity_registry/list"}) or []
            areas = await ws_call(ws, 3, {"type": "config/area_registry/list"}) or []
            states = await ws_call(ws, 4, {"type": "get_states"}) or []
    friendly = {st["entity_id"]: st.get("attributes", {}).get("friendly_name") for st in states}
    by_id = {e["entity_id"]: e for e in ents}
    n_ent = 0
    for eid, flags in exposed.items():
        if not flags.get("conversation"):
            continue
        e = by_id.get(eid, {})
        names = [e.get("name") or friendly.get(eid)] + list(e.get("aliases") or [])
        for name in names:
            if name:
                phrases.add(name)
                n_ent += 1
    for a in areas:
        for name in [a.get("name")] + list(a.get("aliases") or []):
            if name:
                phrases.add(name)
    sources["ha_entity_names"], sources["ha_areas"] = n_ent, len(areas)
    if "kb_items" not in sources:
        sys.exit(f"Kitchen Brain unreachable: {sources.get('kb_error')}")
    json.dump({"sources": sources, "phrases": sorted(p.strip() for p in phrases if p and p.strip())}, sys.stdout, indent=0)


if __name__ == "__main__":
    asyncio.run(main())
