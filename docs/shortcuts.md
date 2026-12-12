# Siri Shortcuts

Home Assistant handles "computer, we're out of eggs" at home. A Shortcut does
the same from an iPhone's own Siri ("Hey Siri, out of eggs"), using the voice
routes the server already has. The reply's `speech` is what Siri says back.

## What works where

- At home on Wi-Fi: works now, against `http://<NetBox address>:8600`.
- Away from home: needs HTTPS and a way in (Tailscale is the plan). Until
  then the Shortcut fails outside the house. The PWA keeps working offline
  and catches up later; a Shortcut does not.

## The routes

All are `POST`, JSON body, and answer `{"speech": "..."}` plus details.

| Say | Route | Body |
| --- | --- | --- |
| "We're out of eggs" | `/api/v1/voice/add` | `{"item": "eggs"}` (optional `"list": "Costco"`, `"quantity": 2`) |
| "We're low on eggs" | `/api/v1/voice/low` | `{"item": "eggs"}` |
| "We bought eggs" | `/api/v1/voice/bought` | `{"item": "eggs"}` |
| "We have eggs" | `/api/v1/voice/have` | `{"item": "eggs"}` |
| "What's on the list?" | `/api/v1/voice/list` | `{}` (optional `"list"`) |

Headers:

- `Content-Type: application/json`
- `X-API-Key: <the key>`, only if the server was started with `BRAIN_API_KEY`.
  Keep the key in the Shortcut, never in a shared one.
- `X-Who: <your name>` (optional): "added by" on the other phone.

## Making one (Shortcuts app)

1. New Shortcut, name it "Out of" (the name is what you say to Siri).
2. Add **Ask for Input**, Text, prompt "Out of what?". Siri asks it out loud.
3. Add **Get Contents of URL**: the `/api/v1/voice/add` address, Method POST,
   the headers above, Request Body JSON with key `item` = Provided Input.
4. Add **Get Dictionary Value** for key `speech` from Contents of URL.
5. Add **Speak Text** (or **Show Result**) with that value.

Copy it and change the route for "Low on", "Bought" and "What's on the list".
