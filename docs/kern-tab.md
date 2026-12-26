# The Gemmy tab: the contract it assumes

People only ever see the name **Gemmy**. "Kern" is the internal name: it stays in this file for the service
(`kern-core`), and in routes, headers, env vars, saved keys and `X-Who`. `web/test/copy.test.ts` guards the app's words.

Kern Phase 1, roadmap P2 item 8 and decision A-6: the assistant is a tab inside the Kitchen
Brain PWA. This file records what the tab (`web/src/kern.ts`) expects from
kern-core. It was written against kern-core on `main`:
- `services/kern-core/src/lib.rs`: `POST /v1/chat` behind `authenticate`.
- `services/kern-core/src/chat.rs`: `ChatRequest {message, history}`, `ChatResponse`.

Streaming, device tokens, confirmations and kill switches were still being built
on other branches (CORE `phase1/core`, SURFACES). Where this file says **assumed**,
the tab was built to that shape; the CORE or SURFACES track should either match it
or tell the KITCHEN track what to change.

## Where kern-core is

- Kitchen Brain's `KERN_ORIGIN` env var: an origin only (`https://kern.example.net`).
  Anything with a path, query or credentials is ignored, and the tab stays off.
- The phone reads it from `GET /api/v1/kern` → `{"origin": "https://…" | null}`.
  This route needs the household key when one is set.
- The page's CSP is `connect-src 'self' <KERN_ORIGIN>`. No other origin can be called.
- No origin set: no Gemmy box, no way into Gemmy, and Home shows only the kitchen.
- The phone calls kern-core **directly**. Kitchen Brain does not proxy chat, so it
  never sees the device token. That means:
  - **kern-core must answer CORS** for the KB origin, for example
    `https://kitchen.example.net`.
  - Allowed headers: `Authorization`, `Content-Type`, `X-Kern-Channel`.
  - Allowed methods: `GET`, `POST`, `PUT`, `DELETE` (settings).
  - It must answer the preflight.
  - kern-core does this for the origins in `KERN_CORS_ORIGINS`.

## The house on Home

`web/src/house.ts` uses `GET` and `POST {origin}/api/v1/home` (kern-core ADR-0040): every device the household lets Gemmy
change, and one change at a time, always where it should end up (`on`, `off`, `brightness`, `play`, `pause`, `volume`),
never a toggle. Read when Home opens, every 10 s while it shows, and after Gemmy answers. A 404 (an older kern-core) hides
the house. What was last seen is kept on the phone and forgotten when the phone is unpaired.

### Reminders

`web/src/reminders.ts` (kern-core ADR-0043). Set in words ("remind me to call the vet tomorrow at 9"), kept by the server, sent to
that person's phones when due. Home asks with the house: `GET /api/v1/reminders` gives `items: [{id, text, at, told}]`. Due
ones sit at the top until "Done"; the rest are the Reminders row. Done and Delete are `DELETE /api/v1/reminders/{id}`; Undo is
`POST {text, at}`. A server without the route shows nothing.

### "Want me to remember that?"

A reply may carry `remember: {text, kind, replaces?: {id, text}}`: something lasting the person just said. It's drawn under the
reply with the exact words. "Remember it" sends `POST /api/v1/me/keep {text, kind, replaces?: id}`; "No thanks" sends nothing.
Nothing is kept without that tap. The answer stays with the chat on the phone (`Msg.keep`).

### Timers

`web/src/timers.ts`. The speaker keeps and rings them (kern-core ADR-0041), so a timer set by voice shows here and one set here
rings there. They come with `GET /api/v1/home` as `timers`: null when no speaker keeps any (no Timer tile), left out when they
couldn't be read (the app keeps counting). `POST {origin}/api/v1/timers {action, id?, seconds?, name?}` starts, adds to, pauses,
resumes or cancels one. The phone only counts along; it can't quiet a ringing speaker, so it says how.

## Credentials (SURFACES track, I-15)

- **Header**: `Authorization: Bearer <device token>` on every request. The token is
  bound to one channel, so the tab also sends `X-Kern-Channel: app`. This matches
  `auth::resolve`, where the header may only repeat the bound channel.
- **Sign in with Avrana** (`web/src/kern-signin.ts`; the Kern repo's `docs/kern-signin.md`) is the normal way in when
  `GET {origin}/api/v1/signin` gives a page. The app keeps a verifier and `state` on the phone, opens Avrana, and trades the code that
  comes back in `#avrana-code=…&state=…` (removed from the address bar at once) at `POST {origin}/api/v1/signin`.
  A different person signing in never finds the last one's chats.
- **Pairing** (the fallback): `kern-admin pair --member <id> --app-url <this app> --minutes 30` prints a one-time code. The tab trades it at
  `POST {origin}/api/v1/pair` (`{"code": "kpc_…"}` → `{"token": "kdt_…"}`, once) and keeps the token. The code is accepted in
  Settings, or in the tab itself when not paired. Accepted forms (`web/src/kern-pair.ts`):
  - `kern-pair:` + base64url JSON `{"code": "kpc_…"}`. Other fields are ignored; the origin comes only from `KERN_ORIGIN`.
  - A link to the app ending `#kern-pair=<that>`. The fragment is removed from the address bar at once.
  - The bare code, or a device token as it is (16 to 512 printable ASCII characters).
- **iOS**: scanning a QR opens Safari, not the installed PWA, and the two have separate storage. So in Safari the code is not
  spent by itself: the tab offers "Copy for the Home Screen app", to paste there.
- **Storage**: the token is kept in this phone's `localStorage` (`k2:kernToken`). The key kept its name through the
  rename to Gemmy, so phones paired before it stay paired, and going back to an older app works too.
  "Unpair this phone" deletes it and asks kern-core to cancel it (`DELETE /api/v1/devices/this`); if that can't be
  reached the phone is still unpaired, and the person is told the access was not cancelled.
- A 401 from kern-core shows the sign-in form in the tab and in Settings. The token is not deleted
  automatically.

## Sending a message

`POST {origin}/v1/chat`. Headers: the credentials above, plus
`Content-Type: application/json` and `Accept: text/event-stream, application/json`.

```json
{
  "message": "do we have eggs",
  "turnId": "9b2f…-uuid",
  "conversationId": "4c1e…-uuid",
  "stream": true,
  "confirmation": { "token": "<server token>", "answer": "yes" },
  "useApi": true
}
```

What each field means:
- `message`: required, at most 2000 characters (kern-core's `MAX_MESSAGE`). A
  confirmation answer sends `"Yes"` or `"No"` here as well, so a server that only
  understands "an exact whole-reply yes" still works.
- `turnId`: a random UUID for each message, kept with it. kern-core answers the same id with its first reply and runs
  nothing twice, so "Try again" after an error, a dropped line, a stop or a closed app sends the **same** id. Asking a
  finished answer afresh, or an edited message, gets a new one. (`useApi` with the same id is a new attempt on the server.)
- `conversationId`: random, one per chat on the phone. A new one starts after 30 quiet minutes.
- No `history`: the conversation is the server's (SA-20); kern-core ignores one, so the app stopped sending it. An
  edit or a fresh ask replaces the old exchange on the phone only when that one changed nothing; an ask that did
  something stays on the page.
- `useApi`: only after the person taps "Use the API instead". See `offer`.
- `stream`: a hint. What decides it is the `Accept` header.
- `confirmation`: only when answering a held write. See below.

Unknown fields are ignored by today's `ChatRequest`, which has no
`deny_unknown_fields`, so this body works against `main` now.

## The reply

### Streaming (assumed SSE shape)

`Content-Type: text/event-stream`. Events, each with JSON `data`:

| event | data | tab does |
|---|---|---|
| `delta` | `{"text": "next words"}` | appends text and redraws only that reply |
| `status` | `{"label": "Checking the kitchen list"}` | shows the label under the reply (optional) |
| `done` | the full `ChatResponse` below | replaces the text with `reply` and finishes |
| `error` | `{"detail": "…", "code": "kill_switch" \| …}` | shows the error; `kill_switch` turns the tab off |

Other rules:
- An event with no name is treated as `delta`.
- Comment lines (`: keep-alive`) are ignored, but count as a sign of life: 90 s with nothing at all ends the wait.
- A stream that ends without `done`, a dropped connection, an app closed mid-reply and no answer at all say "Lost the
  connection. It may still have gone through." with **Check** (the same `turnId`, so nothing runs twice; "Send again"
  after two minutes). Never "nothing changed" unless the server said so.
- **Stop** closes the connection. kern-core isn't told and finishes the turn: "Stopped. It may still finish."

The parser is `web/src/sse.ts`. Its tests cover split chunks, CRLF and
multi-line `data`.

### Non-streaming fallback

Any other content type is read as one JSON `ChatResponse`. That is what kern-core
on `main` returns today. Fields the tab uses:

```json
{
  "reply": "Markdown text",
  "mode": "deterministic | llm | fallback",
  "degraded": ["inference", "kitchen"],
  "confirmation": { "token": "…", "question": "Add eggs, milk and flour to the Fred Meyer list?", "expiresAt": "…" },
  "sources": [{ "kind": "web", "title": "…", "url": "https://…" }, { "kind": "document", "title": "Washer manual", "locator": "Error codes", "citation": "Washer manual, Error codes" }],
  "choices": [{ "label": "Dune (2021)", "send": "the first one", "detail": "not on Avrana yet" }],
  "results": [{ "kind": "list", "action": "add", "title": "Fred Meyer", "rows": [{ "label": "Oat milk", "state": "done" }],
                "more": 0, "undo": { "token": "…", "expiresAt": "…" } }],
  "outcome": "done | partial | failed | asked | answered",
  "changed": true,
  "offer": { "kind": "use_api", "reason": "rate_limited" }
}
```

- `confirmation` is assumed. It is null or absent when nothing is held.
- `tools`, `memoryItems`, `personaVersion` and `timingsMs` are ignored.
- `degraded` is shown by `web/src/kern-note.ts`: `kitchen` / `kitchen-key` say "Couldn't reach the kitchen list", `media`
  (Avrana, Kern Sprint 3) "Couldn't reach Avrana", `home` "Couldn't reach the house"; `inference`, `spend-cap`,
  `personal-provider` and any tag this app does not know say "Answered without the model" (never a wrong specific claim).
- `sources`: web ones are link chips (http and https only, one per address, the site's name beside the title); document ones
  show their name and place. When the reply ends with kern-core's own "Source: …" line for them, that line isn't shown twice.
- `choices`: full-width rows under the newest reply, with `detail` under each. A tap sends `send`, and the list
  collapses to the one chosen.
- `offer`: a "Use the API instead" button, nothing automatic. Only `use_api` is known; any other kind is ignored.
- `route`/`stage` timings are ignored.

### What happened: `results`, `outcome`, `changed` (kern-core ADR-0039)

Built by the server from tool outcomes, never from model text. All optional here: a server without them gets the reply as
plain text, with no tick and no actions.

- `results`: blocks of `kind` `list`, `device`, `memory`, `request`, `stock`, `dishes` or `events`, each with `rows`
  (`label`, `state`, `detail`, `value`, `scope`, `missing`, `send`, `start`, `end`, `allDay`, `calendar`), `action`,
  `title`, `more` and `undo`. `web/src/results.ts` reads them and writes each block's one sentence.
- `outcome`: the tick is drawn only for `done` (or when the server sends none and every row of a write is done).
- `changed`: `false` allows "Try again"; `true`, or nothing, does not.
- The reply's own words are hidden when the rows say the same thing, and kept when the model may have said more.
- A dish row's `send` is offered as "Add carrots".

### Undo

`POST {origin}/api/v1/undo {"token": "…"}` answers `{reply, results, outcome, changed}`; the rows' `state` (`undone`,
`changed`, `failed`, `unsure`) updates the ones on the page. 404 and 410 say it couldn't be undone and drop the button;
a lost connection keeps it for the same token. The button goes at `expiresAt`.

### Errors

| status | shown |
|---|---|
| 401 | "This phone isn't signed in to Gemmy anymore." |
| 403 | "Gemmy won't take that from this phone." |
| 429 | "That's a lot of messages. Try again in a minute." (rate limiter, SA-14) |
| 503 with `{"code": "kill_switch", "detail": "…"}` | the tab turns off and shows the detail |
| anything else | "Gemmy couldn't finish that. It may still have gone through." |

## Server-held confirmations (ADR-0016)

- When kern-core holds a write, its reply carries `confirmation.token` and
  `confirmation.question`. The question is written by the server from the
  arguments.
- The tab shows the question with two full-width buttons naming the act when the question starts with a verb it knows
  ("Turn off all 9 lights" / "Leave them on"), else **Yes** and **No**. A tap sends that exact token
  back, with `answer` set to `yes` or `no`, in the next `/v1/chat`.
- The token is never shown, edited or typed by anyone.
- A held write lasts one turn. Sending any other message marks it "lapsed" on the
  phone, and the server must expire it too.
- Each button can be pressed once. Both are disabled while a message is in flight
  or Gemmy is off.
- Assumed: kern-core runs the stored call on `answer: "yes"` with a matching
  unexpired token for the same principal and channel, and drops it on `"no"`.

## Kill switch (SA-30)

- `GET {origin}/v1/status`, with the same credentials, returns
  `{"enabled": true}` or `{"enabled": false, "reason": "…"}`. Assumed.
- The tab checks it on opening the tab, on coming back to the app, and once a minute
  while the tab is open. Any other answer counts as on: a 404, for example, because
  the route doesn't exist yet.
- When off:
  - a red line "Gemmy is off · reason" shows;
  - the box is disabled;
  - confirmation buttons are disabled.
- A 503 `kill_switch` from `/v1/chat` has the same effect.
- Kitchen Brain is unaffected. The list, Pantry and Tonight keep working, which is
  the roadmap's rollback.

## Rendering model output (SA-41)

`web/src/markdown.ts` parses a small Markdown into plain values, then builds DOM
with `createElement` and `textContent` only. Never `innerHTML`.

- Raw HTML shows as its characters.
- Images (`![alt](src)`) show only their alt words, and nothing is fetched. The CSP
  also has `img-src 'self'`.
- Links are allowed only for `http`, `https` and `mailto` without credentials.
  They get `rel="noopener noreferrer nofollow"`, `target="_blank"` and
  `referrerpolicy="no-referrer"`. Any other link becomes its words.
- Supported: paragraphs, line breaks, headings (drawn small), bold, italic, inline code, fenced code (with a Copy
  button), bullet and numbered lists (nested up to six deep), tables, quotes, rules and bare http(s) addresses.
- Tables and code slide inside their own box; the page never scrolls sideways.

The CSP header, sent by Kitchen Brain on every response:
```
default-src 'self'; script-src 'self'; style-src 'self' 'sha256-…'; img-src 'self';
font-src 'self'; connect-src 'self' <KERN_ORIGIN>; manifest-src 'self'; worker-src 'self';
object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'
```
- The hash is for `index.html`'s one inline style, and `web/test/csp.test.ts`
  keeps the two in step.
- Also sent: `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and
  `X-Frame-Options: DENY`.

## The thread and the header

- An exchange is one section: the ask as a band (it sticks while its answer scrolls), then the answer. The band is a
  button: Copy, Copy the answer, Ask again, Edit, Delete this chat; while stuck, a tap scrolls to the ask.
- Numbered steps come only from a real ordered list; each step can be crossed off.
- **Earlier** lists asks by day with what came of each, searchable, with New chat at the top. No titles.
- A first run shows three things to ask; after that the last exchange is there on arrival.

## The chats on the phone (`web/src/chats.ts`)

- `k2:gemmyChats` holds the chats (`id` = `conversationId`, title, time, messages), `k2:gemmyChat` the open one. On first
  start the old single conversation (`k2:kernChat`, `k2:kernConversation`) becomes the first chat, and the old copy goes
  once the new one is saved. Chats saved by older builds load as they are (tested).
- Caps: 200 chats, 200 messages each, about 1.2 MB in all; the oldest go first, never the open one or one with a reply
  coming. When the phone's storage is full, fewer are kept instead of failing.
- Delete has Undo and is on this phone only; "Forget our conversations" clears the server's and the phone's.
- Each chat waits for its own reply, so another can be used meanwhile.

## Settings > Gemmy (`web/src/me.ts`, `web/src/me-api.ts`)

Each part is asked for on its own and shown only if the server has it. "Doesn't have it" is 404, 405 **or 403**: kern-core
`1bc9c21` answers a path it doesn't know with 403 (seen on the real image, 2026-12-23).

| part | routes |
|---|---|
| Connections | `GET/POST /api/v1/me/connectors`, `PUT {"enabled"}` / `DELETE /api/v1/me/connectors/{id}` |
| Avrana | `GET/PUT {"token"}/DELETE /api/v1/me/media-link`; `PUT /api/v1/me/media-link/voice {"enabled"}`, shown only when GET has `voice`; `PUT /api/v1/me/media-link/claude {"enabled"}`, shown only when GET has `claude`. Hidden when `configured` is false |
| Documents | `GET /api/v1/knowledge`, `POST /api/v1/knowledge/upload?filename=&title=&scope=` (the file as the body, 25 MB), `DELETE /api/v1/knowledge/{id}`. Just you unless "Share with the household" is on |
| How it answers | `GET/PUT /api/v1/me/settings`: `cloudOptIn`, and `personalProvider` only when the server sends it |
| About you | `GET/PUT /api/v1/me/about {"text"}`, up to `max`. `withheld` means their own assistant account isn't sent it, and the page says so |
| Still true? | `GET /api/v1/me/old`, `POST /api/v1/me/old/{id}` for yes, the usual delete for Forget |
| What it knows | `/api/v1/me/remembered`, `/api/v1/memory`, `DELETE /api/v1/me/conversations` |

- `GET /api/v1/today` (Kern ADR-0044): the weather and the next week off this member's calendars, for Home. Asked every five
  minutes at most, kept on the phone as `k2:kernDay` under the member's name, and dropped when someone else signs in.
- Calendar addresses and tokens go up once in a request body, are never shown again and never kept on the phone.
  `webcal://` becomes `https://`; plain `http://` is refused.
- A 400, 403, 409 or 422 shows the server's own `detail`, so those sentences must be fit for people.
- Where the hints come from: Google's "Secret address in iCal format" (support.google.com/calendar/answer/37648) and
  iCloud's Public Calendar link (support.apple.com/guide/iphone/iph7613c4fb). iCloud has no private address.

## Layout and iPhone notes

- Paired, `body.chatting` fixes the page and only `#view` scrolls. Order: header, chat, box, tab bar.
- iOS puts the keyboard over the page and shrinks only the visual viewport, so while the box has focus the page is fitted to
  `visualViewport` (`fit()` in `composer.ts`) and the tab bar hides. Pulling the chat down puts the keyboard away.
- Sending keeps the keyboard up.
- It stays at the newest line until you scroll up, by any amount; reaching the end, or sending, takes hold again.
  Otherwise a "jump to the latest" button shows.
- The box is 17 px, so iOS doesn't zoom, and grows to about a third of the screen. With a mouse and keyboard Enter sends and
  Shift+Enter is a new line; on a phone Enter is a new line and the button sends.
- A reply on its way shows the server's `status` label ("Working on it" until there is one, "Still working on it" after
  10 s). At most one drawing per frame.
- Screen readers: the log is `role="log"` with `aria-live="off"`; a separate polite line says "Gemmy is working on it" and
  then the finished reply once.
- Ids come from `crypto.getRandomValues`, because `crypto.randomUUID` needs HTTPS and the LAN is still HTTP. Copy falls
  back to `execCommand` for the same reason.
- The service worker only caches the app's own shell and never touches kern-core requests.

## The + window, the mic and alerts

- The + in the bottom bar opens the chat window with the keyboard up. It shows only the box until something is asked, or the
  reply that's still coming. "Full screen" opens the conversation.
- `GET /v1/status` says `listen` and `alerts`. The mic button and the alert switches show only when true and the browser can.
- Mic: the phone records up to a minute, makes a 16 kHz mono WAV and posts it to `/api/v1/listen`. Send sends the words as a normal
  message; if the minute runs out they land in the box. Cancel, closing the window or leaving the app drops the recording.
- Alerts: "Alert this phone too" in the timer sheet and "Timer and reminder alerts" in Gemmy's settings subscribe with `POST /api/v1/push`
  (`alerts.ts`); `sw/sw.ts` shows them. iPhones need the Home Screen app. Signing in again re-subscribes, unpairing ends them.

## House rules for the look

- Five text sizes (13, 15, 17, 20, 28 px at the standard setting), plus the big timer and dimmer numbers. Blue words can be tapped.
- One solid blue button per card or form. `--accent-fill` is for solid buttons, `--accent` for words, so dark mode has no pale slabs.
- Everything you tap is at least 44 by 44. Sheets close with "Close"; "Done" only means you did something.
- Anything that can't be undone asks first (a menu for one thing, a screen for a lot).
- A sync replaces every list line with a new copy. Changes go through `lineNow()` in `actions.ts`, never the copy a row was drawn from.
- `live.ts` says timer, reminder and light changes to screen readers. Redraws keep the focus (`holdFocus()` in `render.ts`).
- Gemmy settings goes back to where it was opened from.
