# Kern tab: the contract it assumes

Kern Phase 1, roadmap P2 item 8 and decision A-6: Kern is a tab inside the Kitchen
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
- No origin set: there is no Kern place in the bottom bar.
- The phone calls kern-core **directly**. Kitchen Brain does not proxy chat, so it
  never sees the device token. That means:
  - **kern-core must answer CORS** for the KB origin, for example
    `https://kitchen.example.net`.
  - Allowed headers: `Authorization`, `Content-Type`, `X-Kern-Channel`.
  - Allowed methods: `GET`, `POST`.
  - It must answer the preflight.
  - Assumed. Today kern-core only checks `Origin` on `/mcp`, and `/v1/chat` has no
    CORS layer.

## Credentials (SURFACES track, I-15)

- **Header**: `Authorization: Bearer <device token>` on every request. The token is
  bound to one channel, so the tab also sends `X-Kern-Channel: app`. This matches
  `auth::resolve`, where the header may only repeat the bound channel.
- **Pairing**: `kern-admin pair --member <id> --app-url <this app> --minutes 30` prints a one-time code. The tab trades it at
  `POST {origin}/api/v1/pair` (`{"code": "kpc_…"}` → `{"token": "kdt_…"}`, once) and keeps the token. The code is accepted in
  Settings, or in the tab itself when not paired. Accepted forms (`web/src/kern-pair.ts`):
  - `kern-pair:` + base64url JSON `{"code": "kpc_…"}`. Other fields are ignored; the origin comes only from `KERN_ORIGIN`.
  - A link to the app ending `#kern-pair=<that>`. The fragment is removed from the address bar at once.
  - The bare code, or a device token as it is (16 to 512 printable ASCII characters).
- **iOS**: scanning a QR opens Safari, not the installed PWA, and the two have separate storage. So in Safari the code is not
  spent by itself: the tab offers "Copy for the Home Screen app", to paste there.
- **Storage**: the token is kept in this phone's `localStorage` (`k2:kernToken`).
  "Unpair this phone" deletes it. Revoking happens on the server.
- A 401 from kern-core shows "pair it again". The token is not deleted
  automatically.

## Sending a message

`POST {origin}/v1/chat`. Headers: the credentials above, plus
`Content-Type: application/json` and `Accept: text/event-stream, application/json`.

```json
{
  "message": "do we have eggs",
  "turnId": "9b2f…-uuid",
  "conversationId": "4c1e…-uuid",
  "history": [{ "role": "user", "content": "…" }, { "role": "assistant", "content": "…" }],
  "stream": true,
  "confirmation": { "token": "<server token>", "answer": "yes" }
}
```

What each field means:
- `message`: required, at most 2000 characters (kern-core's `MAX_MESSAGE`). A
  confirmation answer sends `"Yes"` or `"No"` here as well, so a server that only
  understands "an exact whole-reply yes" still works.
- `turnId`: a new random UUID for each message, so retries are idempotent (ADR-0016
  rule 5). Assumed field name.
- `conversationId`: random, kept until "Clear this conversation". Assumed.
- `history`: the last 6 finished turns, oldest first, in today's `HistoryTurn`
  shape. Roadmap P2 item 3 moves history to the server (SA-20 extended). kern-core
  should then **ignore** this field, because a phone can forge it. The tab keeps
  sending it until CORE says to stop.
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
- Comment lines (`: keep-alive`) are ignored.
- A stream that ends without `done` keeps the text it got. If it got nothing, it
  says "Kern didn't answer."
- A dropped connection shows "That got cut off."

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
  "confirmation": { "token": "…", "question": "Add eggs, milk and flour to the Fred Meyer list?", "expiresAt": "…" }
}
```

- `confirmation` is assumed. It is null or absent when nothing is held.
- `tools`, `memoryItems`, `personaVersion` and `timingsMs` are ignored.
- `degraded` is shown by `web/src/kern-note.ts`: `kitchen` / `kitchen-key` say "Couldn't reach the kitchen list", `media`
  (Avrana, Kern Sprint 3) "Couldn't reach Avrana", `home` "Couldn't reach the house"; `inference`, `spend-cap`,
  `personal-provider` and any tag this app does not know say "Answered without the model" (never a wrong specific claim).
- Fields Kern Sprint 3 added and this tab ignores on purpose: `offer` (a "use the API instead" offer after a personal
  provider failed; the provider is off unless Kern is configured for it), `route`/`stage` timings, and `personalProvider`
  in `GET/PUT /api/v1/me/settings` (only shown to a member who has a personal provider; `cloudOptIn` is unchanged and
  still accepted alone). Checked against Kern `sprint/s3-integration` e2f9278 and `sprint/s3b-core` (2026-12-19 convergence, reports/conv-kb.md in the sprint folder).

### Errors

| status | shown |
|---|---|
| 401 | "This phone's Kern pairing isn't accepted. Pair it again in Settings." |
| 403 | "Kern won't take that from this phone." |
| 429 | "That's a lot of messages. Try again in a minute." (rate limiter, SA-14) |
| 503 with `{"code": "kill_switch", "detail": "…"}` | the tab turns off and shows the detail |
| anything else, or no answer within 90 s | "Kern couldn't answer just now." or "Couldn't reach Kern." |

## Server-held confirmations (ADR-0016)

- When kern-core holds a write, its reply carries `confirmation.token` and
  `confirmation.question`. The question is written by the server from the
  arguments.
- The tab shows the question with **Yes** and **No**. A tap sends that exact token
  back, with `answer` set to `yes` or `no`, in the next `/v1/chat`.
- The token is never shown, edited or typed by anyone.
- A held write lasts one turn. Sending any other message marks it "lapsed" on the
  phone, and the server must expire it too.
- Each button can be pressed once. Both are disabled while a message is in flight
  or Kern is off.
- Assumed: kern-core runs the stored call on `answer: "yes"` with a matching
  unexpired token for the same principal and channel, and drops it on `"no"`.

## Kill switch (SA-30)

- `GET {origin}/v1/status`, with the same credentials, returns
  `{"enabled": true}` or `{"enabled": false, "reason": "…"}`. Assumed.
- The tab checks it on opening the tab, on coming back to the app, and once a minute
  while the tab is open. Any other answer counts as on: a 404, for example, because
  the route doesn't exist yet.
- When off:
  - a red line "Kern is off · reason" shows;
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
- Supported: paragraphs, line breaks, headings (drawn small), bold, italic, inline
  code, fenced code, bullet and numbered lists, quotes and rules.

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

## "Remember this"

- Every message has a ··· menu with **Remember this** and **Copy**.
- Remember this puts `Remember that <the words>` in the box, for the person to read,
  edit and send as their own message.
- kern-core's deterministic `Remember` intent handles it: explicit "remember" (owner
  answer #7), grounded in the person's own words (ADR-0016 rule 1). The model is
  not involved, and nothing is saved without a send.

## Layout and iPhone notes

- The message box sits at the top, like the add box, so the iOS keyboard never covers
  it. Exchanges are newest first under it.
- Each exchange shows your words, then Kern's.
- Rows are on hairlines, with mono labels and no cards or bubbles, following the
  till-roll rules in `AGENTS.md`.
- Skeleton lines appear in a reply only after 250 ms. "Thinking" appears after 1 s.
  Streamed text replaces them as it arrives.
- The input is 16 px, so iOS doesn't zoom, with `enterkeyhint="send"`.
- Ids come from `crypto.getRandomValues`, because `crypto.randomUUID` needs HTTPS
  and the LAN is still HTTP.
- The service worker only caches the app's own shell and never touches kern-core
  requests.
- The last 60 messages are kept on the phone (`k2:kernChat`). Clear removes them.
  Messages still in flight are never saved.
