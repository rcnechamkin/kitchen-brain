# Kroger (Fred Meyer)

Fred Meyer is a Kroger banner, so Kroger's public API (developer.kroger.com, v1) gives
Kitchen Brain four things for the list that shops there:

1. **Aisles.** Each open line shows where it is in the household's store ("Aisle 12"),
   and the list is in that store's walking order.
2. **Products.** Pick once which Kroger product a list item means (for example, "Oat
   Milk" means Silk Oat Milk 64 oz). Kitchen Brain remembers the pick for that item.
   **By default (nothing picked), an item is "any brand" of its name**: Kroger's top
   search result sets the package size, and the item is the cheapest product in that size
   among the top 10 results that the store has that day, sale prices counting. (Plain
   cheapest would nearly always be the smallest package.) The line reads "Aisle 12 · Any
   brand". To change it, pick one product, or search other words ("2% milk half gallon")
   and tap **Any brand** for those. "Back to the default" undoes either. (Since
   2026-12-16; before that, unpicked items were "Likely" guesses that never went to the
   cart.)
3. **Prices.** A picked product shows its price, or "$2.99 sale" when it's on sale. It
   also shows "Out at the store" when the store has none. The top of the list estimates
   the total for the picked lines.
4. **Send to cart.** The open lines that have a picked product go into the household's
   Kroger cart at their quantity. This works from the app, or by saying "send the Fred
   Meyer list to my cart". It only ever adds to the cart. You check out and pay in the
   Fred Meyer app yourself.

All of it is off until the Kroger keys are on the G9. While they're missing, the
routes return 404 and the app shows nothing.

## One-time setup (owner)

### 1. The Kroger app (developer.kroger.com)

Create a **Production** app with the **Products**, **Locations** and **Cart** (public)
APIs. Under redirect URIs, add exactly:

```
http://localhost:8600/kroger/callback
```

Kroger only sends you back to a redirect URI registered on the app, and it must match
exactly. Kroger's own examples use `http://localhost:…`. Nothing documents whether plain
http on a LAN address (`http://10.0.0.58:8600`) is accepted, so the connect step uses
localhost through an SSH tunnel. Once Kitchen Brain has an HTTPS domain, do three
things:

- Register `https://<domain>/kroger/callback` on the app.
- Put `KROGER_REDIRECT_URI=https://<domain>/kroger/callback` in `secrets/kroger.env`.
- Restart the api.

A *Certification* app's keys only work against `https://api-ce.kroger.com`. If you use
one, also put `KROGER_API_BASE=https://api-ce.kroger.com` in the file.

### 2. Save the keys on the G9

Run this in a shell on the G9. The secret is typed at a hidden prompt, so it never
lands in shell history:

```sh
cd ~/kitchen/kitchen-brain && mkdir -p -m 700 secrets && read -rp 'Kroger client id: ' KID && read -rsp 'Kroger client secret: ' KSEC && echo && (umask 077 && printf 'KROGER_CLIENT_ID=%s\nKROGER_CLIENT_SECRET=%s\n' "$KID" "$KSEC" > secrets/kroger.env) && chmod 0400 secrets/kroger.env && unset KID KSEC && docker compose -f docker-compose.dev.yml restart api
```

The file is mounted read-only into the api container at `/run/secrets/kroger.env`, so
it isn't in `docker inspect`, the image or the database. The api log says only
`kroger: on` or `kroger: off`, never the keys. To replace the keys, first run
`chmod 600 secrets/kroger.env`, then run the line again.

### 3. Pick the store

In the app, go to Settings → Kroger → Store. Type your ZIP and tap your Fred Meyer.

Settings → Kroger → Its list sets which Kitchen Brain list shops there. It starts as
"Fred Meyer".

### 4. Connect the Kroger account (for Send to cart)

On the PC, open a tunnel to the G9 and leave it open:

```sh
ssh -N -L 8600:127.0.0.1:8600 g9
```

Then:

1. Open http://localhost:8600/kroger/connect in a browser on the PC and press **Connect
   Kroger**. If the household key is on, the page asks for it first.
2. Sign in at Kroger and allow it.
3. The page says "Kroger's connected". Close the tab and the tunnel.

Settings → Kroger → Account shows Connected (on the phones within a minute), and has a
Disconnect button. Kroger's refresh tokens last about six months. When one stops working,
Kitchen Brain marks the account not connected, and voice says "Your Kroger account isn't
connected yet". Connect again the same way. Only Kroger's `invalid_grant` does that; if Kroger
refuses for another reason (the app's own keys, say) the account stays connected, sending
says it couldn't reach Kroger, and the server log has a line starting `kroger:`.

## How it works

- **Server.** `src/kroger.rs` holds the client, the routes and their SQL (an exception
  to "all SQL in store.rs"). The tables are in `migrations/0013_kroger.sql`.
- **App.** `web/src/kroger.ts` has the picker, the Settings sheets and Send to cart.
  `web/src/walk.ts` has the walking order, labels and estimate as pure functions,
  tested in `web/test/walk.test.ts`.
- **Tokens.**
  - The app token (client credentials, `product.compact`) is kept in memory until a
    minute before it expires.
  - The household's access token is also kept only in memory.
  - Its refresh token is in `kroger_account`. No route ever returns it, and it's
    useless without the client secret, which is only in `secrets/kroger.env`, not in
    the database or its backups. Kroger replaces it on every refresh, so refreshes run
    one at a time.
- **Connect step.** It's a form POST (with the household key, when one is set). That
  creates a one-use state, good for 10 minutes, and puts it in a cookie (`HttpOnly`,
  `SameSite=Lax`, path `/kroger`). The callback only accepts the state if this server
  made it in the last 10 minutes and the browser's cookie holds the same value. A
  forged or replayed callback connects nothing.
- **Rate limits.** Products allows 10,000 calls a day.
  - Searches and products are cached in Postgres. Prices, promos and stock are shown for
    a day. Aisles (and search results) are used for a week if Kroger can't be reached.
  - One look at the list makes at most one batched product call, plus up to 8 new
    searches. The rest of the searches happen on the next look.
  - The app asks again only when the list changes, or after 10 minutes (1 minute while
    some lines have nothing yet).
  - A 429 stops calls for as long as Kroger asks, between 1 minute and 1 hour. Errors
    stop them for 1 minute.
  - There's a hard cap of 8,000 product and location calls a day.
- **Pictures.** Pictures come through `/kroger/img/{productId}`, because the page's CSP
  only allows images from Kitchen Brain itself. They only come from
  `https://www.kroger.com/product/images/`, only for products Kroger listed, and are at
  most 2 MB. The service worker doesn't cache `/kroger/`.
- **Walking order.** The list keeps the household's aisle headings, and an item stays
  under the aisle someone moved it to, so the household's own edits win. Kroger's aisle
  numbers only set the order:
  - Each heading sits at the middle Kroger aisle number of its items.
  - A heading Kroger hasn't placed yet (produce, or things without a product) stays
    right after the heading it follows in the learned walk.
  - Inside a heading, items go by Kroger aisle, side, bay and shelf.
  - A provisional guess (the top search result) is used for ordering, and is labelled
    "Likely".
- **Picks.** A pick is per item, whichever store's list it's on.
  - "Any brand" (picked, or the default) is settled again at send time: that moment's
    cheapest in-stock product in the top result's size (one batched price refresh if
    prices are a day old). A line whose name is too short to search (under 3 letters), or
    whose search turns up nothing, needs a pick and isn't sent.
  - A pick is either `product_id` or `any_term` in `kroger_choices`
    (`migrations/0014_kroger_any_brand.sql`).
  - A line already sent with the same product and quantity isn't sent again (the app
    offers "Send again").
  - Sending never ticks anything off. The cart isn't the trip.
- **Sending twice at once.** One send runs at a time (`send_turn`), so two phones, or a phone and
  "send the list to my cart", pressing together take turns: the second sees what the first sent
  and reports it as already there. `POST /api/v1/kroger/cart` also takes `{requestId}` (8-100
  letters, digits or `-_.:`, chosen by the caller for that press; the same rule as `/inventory`): the same id again returns the first answer
  with `replayed: true` and adds nothing, the same id with `again` different is a 409, and a send
  that failed is not remembered, so the id can be retried. Answers are kept 30 days like
  `/inventory`'s (`applied_requests`). The app doesn't send an id yet (it doesn't retry); Kern's
  tools should. One server process is assumed. A crash between Kroger accepting the add and
  Kitchen Brain recording it would let a later press add the line again (the same window as
  before this change), and Kroger has no idempotency key to close it.
- **Substitutes.** `GET /api/v1/kroger/substitutes/{item}`: see `docs/products.md`. It only
  suggests. It reads the same cached searches and prices as the picker.

## Rollback

The integration is off without `secrets/kroger.env`. To turn it off, delete the file
(`rm secrets/kroger.env`) and restart the api. The tables can stay. To go back to an
image from before "any brand" (`kitchen-brain-api:pre-anybrand`), first run
`DELETE FROM kroger_choices WHERE any_term IS NOT NULL`. The image before this
change is tagged in the deploy notes, and `migrations/0013_kroger.sql` only adds tables.
