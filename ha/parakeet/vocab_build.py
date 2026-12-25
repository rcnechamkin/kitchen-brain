#!/usr/bin/env python3
"""Builds the puck's correction vocabulary (vocab.json) from the household's own names.

Runs inside the home-assistant container (it has aiohttp and reaches both services on
127.0.0.1); vocab-refresh.sh feeds it an HA token on stdin (line 1) and, when Kitchen Brain
has an API key, `KBKEY=<key>` (line 2), and writes stdout to ~/parakeet-fix/data/vocab.json.
Read-only: GETs and HA registry list calls only.

Fails loudly (non-zero exit, one ERROR line on stderr, nothing on stdout) when Kitchen
Brain refuses the key (2), is unreachable or answers nonsense (3), or HA refuses the token
(4): an empty or half vocabulary must never replace the good one. With no key set on the
server nothing is sent and nothing changes.

Sources: Kitchen Brain item names (/api/v1/items) and stores (/api/v1/lists), and Home
Assistant entities exposed to Assist (their names and aliases) plus area names/aliases.
"""
import asyncio, json, os, sys

import kbauth

HA = os.environ.get("HA_URL", "http://127.0.0.1:8123")
KB = os.environ.get("KB_URL", "http://127.0.0.1:8600")


async def ws_call(ws, n, msg):
    await ws.send_json({"id": n, **msg})
    while True:
        r = await ws.receive_json()
        if r.get("id") == n:
            return r.get("result") if r.get("success") else None


def kb_names(key):
    """(items, stores) from Kitchen Brain; raises kbauth.KBError (KBAuthError on 401/403)."""
    items = kbauth.expect_list(kbauth.get_json(f"{KB}/api/v1/items", key), "items", str)
    lists = kbauth.expect_list(kbauth.get_json(f"{KB}/api/v1/lists", key), "lists", dict)
    return items, [l["name"] for l in lists if l.get("name")]


async def ha_names(tok):
    """(exposed, entity registry, areas, states) from Home Assistant."""
    import aiohttp
    async with aiohttp.ClientSession() as s:
        async with s.ws_connect(f"{HA}/api/websocket") as ws:
            await ws.receive_json()
            await ws.send_json({"type": "auth", "access_token": tok})
            if (await ws.receive_json())["type"] != "auth_ok":
                kbauth.log("Home Assistant refused the token")
                sys.exit(kbauth.EXIT_HA)
            r = await ws_call(ws, 1, {"type": "homeassistant/expose_entity/list"})
            if r is None:
                kbauth.log("Home Assistant would not list the entities exposed to Assist")
                sys.exit(kbauth.EXIT_HA)
            exposed = r.get("exposed_entities", {})
            ents = await ws_call(ws, 2, {"type": "config/entity_registry/list"}) or []
            areas = await ws_call(ws, 3, {"type": "config/area_registry/list"}) or []
            states = await ws_call(ws, 4, {"type": "get_states"}) or []
    return exposed, ents, areas, states


async def main():
    tok, key, _ = kbauth.read_token_and_key(sys.stdin)
    phrases, sources = set(), {}
    try:  # blocking stdlib HTTP, off the event loop
        items, stores = await asyncio.to_thread(kb_names, key)
    except kbauth.KBError as e:
        kbauth.die(e)  # no vocabulary at all beats a vocabulary with no household in it
    phrases.update(items)
    phrases.update(stores)
    sources["kb_items"], sources["kb_stores"] = len(items), len(stores)
    exposed, ents, areas, states = await ha_names(tok)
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
    if not items:
        kbauth.log("Kitchen Brain has no items: refusing to write a vocabulary without the household's names")
        sys.exit(kbauth.EXIT_KB)
    json.dump({"sources": sources, "phrases": sorted(p.strip() for p in phrases if p and p.strip())}, sys.stdout, indent=0)


if __name__ == "__main__":
    asyncio.run(main())
