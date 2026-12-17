// Kroger (Fred Meyer): the store's real aisles and walking order on its list, the product
// each item means there (picked once, remembered), prices, and "Send to cart". All of it
// stays hidden until the server has Kroger's keys. Sending only fills the household's
// Kroger cart; checking out and paying happen in the Fred Meyer app.
import { api, HttpError } from "./api";
import { button, el } from "./dom";
import { notify } from "./notice";
import { close, open } from "./sheet";
import { save, state } from "./state";
import { alsoHere } from "./stores";
import type { Entry, KLocation, KProduct } from "./types";
import { aisleLabel, brandLabel, estimate, money, needsPick, priceLabel, stockLabel } from "./walk";

let redraw: () => void = () => {};

export function onKrogerChange(fn: () => void): void {
  redraw = fn;
}

/** The list that shops at the Kroger store, once Kroger is on and a store is picked. */
export function krogerList(): string | null {
  const s = state.kroger.status;
  return s?.enabled && s.store && s.listId ? s.listId : null;
}

export const isKrogerList = (listId: string | null): boolean => !!listId && krogerList() === listId;

/** Kroger is on (the server has its keys). */
export const krogerOn = (): boolean => !!state.kroger.status?.enabled;

const storeName = (): string => state.lists.find((l) => l.id === state.kroger.status?.listId)?.name ?? "Fred Meyer";

/** Open lines at the Kroger list: its own unbought ones, and other stores' that sell there. */
export function krogerLines(): Entry[] {
  const id = krogerList();
  if (!id) return [];
  return [...(state.entries[id] ?? []).filter((e) => !e.checked), ...alsoHere(state.entries, state.lists, id)];
}

let statusAt = 0;
let itemsAt = 0;
let itemsFor = "";
let busy = false;

/** Ask the server how Kroger stands (once a minute) and, when the Kroger list changed or
 *  ten minutes went by, each open item's product there. Offline: keep what's saved. */
export async function refreshKroger(force = false): Promise<void> {
  if (busy || !state.online || state.locked) return;
  busy = true;
  try {
    if (force || !state.kroger.status || Date.now() - statusAt > 60_000) {
      state.kroger.status = await api.kroger();
      statusAt = Date.now();
    }
    if (!krogerList()) {
      state.kroger.items = {};
      return;
    }
    const lines = krogerLines().filter((e) => e.itemId);
    const key = lines.map((e) => e.itemId).sort().join(",");
    // The server looks a few new things up per visit; come back sooner while some have nothing yet.
    const gaps = lines.some((e) => !state.kroger.items[e.itemId!]);
    const due = Date.now() - itemsAt > (gaps ? 60_000 : 600_000);
    if (force || key !== itemsFor || due) {
      state.kroger.items = (await api.krogerItems()).items;
      itemsFor = key;
      itemsAt = Date.now();
    }
  } catch {
    // Kroger or the server is down: the saved copy stands.
  } finally {
    busy = false;
    save();
    redraw();
  }
}

/** Small print for a line at the Kroger list: "Aisle 12 · Any brand · $2.99 sale". Price and stock only for a picked product. */
export function krogerNotes(entry: Entry): string[] {
  if (!isKrogerList(state.list) || !entry.itemId) return [];
  const info = state.kroger.items[entry.itemId];
  return [aisleLabel(info), brandLabel(info), info?.chosen ? priceLabel(info.product) : "", info?.chosen ? stockLabel(info.product) : ""].filter(Boolean);
}

/** The line at the top of the Kroger list: about what it costs, how many need a product, and Send to cart. */
export function cartLead(): HTMLElement | null {
  if (!isKrogerList(state.list)) return null;
  const lines = krogerLines();
  if (!lines.length) return null;
  const { cents } = estimate(lines, state.kroger.items);
  const pick = needsPick(lines, state.kroger.items).length;
  const words = [cents ? `About ${money(cents)}` : "", pick ? `${pick} to pick` : ""].filter(Boolean).join(" · ");
  // Pick stays next to Send to cart while lines still need a product (the owner asked, 2026-12-16).
  const actions = [
    ...(pick ? [button("link", pickAll, "Pick")] : []),
    ...(state.kroger.status?.connected ? [button("link", () => void sendToCart(), "Send to cart")] : []),
  ];
  if (!words && !actions.length) return null;
  return el("p", { className: "lead" }, words, ...(actions.length ? [el("span", { className: "actions" }, ...actions)] : []));
}

/** Pick a product for each open line that has none yet, one after another. */
export function pickAll(): void {
  const waiting = needsPick(krogerLines(), state.kroger.items);
  openPicker(waiting.map((e) => ({ itemId: e.itemId!, name: e.name })));
}

async function sendToCart(again = false): Promise<void> {
  try {
    const r = await api.krogerCart(again);
    const pick = r.needPick.length;
    if (r.sent.length) notify(`${r.sent.length} sent to your Kroger cart${pick ? ` · ${pick} to pick` : ""}`, pick ? pickAll : undefined, undefined, "Pick");
    else if (pick) notify(`Pick products first · ${pick} to go`, pickAll, undefined, "Pick");
    else if (r.already.length) notify("Already in your cart", () => void sendToCart(true), undefined, "Send again");
    else notify("Nothing to send");
  } catch (e) {
    if (e instanceof HttpError && e.status === 409) {
      if (state.kroger.status) state.kroger.status.connected = false;
      notify("Connect your Kroger account in Settings first");
    } else notify(state.online ? "Couldn't reach Kroger. Try again." : "Offline. Try again with signal.");
  }
}

/** A product as a row: picture, name, then brand · size · price · aisle. */
function productRow(p: KProduct, on: boolean, pick: () => void): HTMLLIElement {
  const facts = [p.brand, p.size, priceLabel(p), aisleLabel({ product: p, chosen: true }), stockLabel(p)].filter(Boolean).join(" · ");
  const picture = p.image
    ? [el("img", { className: "thumb", src: `/kroger/img/${encodeURIComponent(p.productId)}`, alt: "", loading: "lazy", width: 44, height: 44 })]
    : [el("span", { className: "thumb" })];
  const text = el("span", { className: "text" }, el("span", {}, p.description || p.productId), ...(facts ? [el("small", {}, facts)] : []));
  return el("li", {}, Object.assign(button("choice", pick, el("span", { className: "product" }, ...picture, text)), { ariaPressed: String(on) }));
}

interface Pickable {
  itemId: string;
  name: string;
}

/** Which product an item means at the store: search (starting from its name), tap one. With
 *  several items it goes on to the next; `back` is where it ends up. */
export function openPicker(items: Pickable[], at = 0, back: () => void = close): void {
  const item = items[at];
  if (!item) return back();
  const next = (): void => (at + 1 < items.length ? openPicker(items, at + 1, back) : back());
  const current = state.kroger.items[item.itemId];
  const results = el("ul", { className: "choices products" });
  const said = el("p", { className: "count late" }, "Looking");
  const words = el("input", { type: "search", value: item.name, maxLength: 60, enterKeyHint: "search", autocapitalize: "none", ariaLabel: "Search Kroger" });
  const form = el("form", { className: "newaisle" }, words, el("button", { className: "link" }, "Search"));
  // The words the results on show came from: "Any brand" means the cheapest of those.
  let shown = item.name;
  const choose = async (choice: { productId: string } | { anyBrand: string }): Promise<void> => {
    try {
      state.kroger.items[item.itemId] = await api.krogerChoose(item.itemId, choice);
      save();
      redraw();
      next();
    } catch (e) {
      notify(e instanceof HttpError && e.status === 404 && "anyBrand" in choice ? "Nothing found for that. Try other words." : "Couldn't save that. Try again.");
    }
  };
  const anyBrand = el("div", { className: "anybrand" });
  const look = async (q: string): Promise<void> => {
    said.textContent = "Looking";
    said.className = "count late";
    results.replaceChildren();
    try {
      const { products } = await api.krogerSearch(q);
      shown = q;
      said.textContent = products.length ? "" : "Nothing found. Try other words.";
      const exact = !!current?.chosen && !current.anyBrand;
      results.replaceChildren(...products.map((p) => productRow(p, exact && current!.product.productId === p.productId, () => void choose({ productId: p.productId }))));
      const already = !!current?.anyBrand && current.anyBrand === q.trim().toLowerCase().replace(/\s+/g, " ");
      const any = Object.assign(button("wide", () => void choose({ anyBrand: shown }), "Any brand"), { ariaPressed: String(already) });
      anyBrand.replaceChildren(...(products.length ? [any, el("small", {}, "Each time, the cheapest brand in the top result's size")] : []));
    } catch (e) {
      said.textContent = e instanceof HttpError && e.status === 422 ? "Type at least 3 letters." : "Couldn't reach Kroger. Try again.";
    }
    said.className = "count";
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    words.blur();
    void look(words.value);
  };
  const forget = async (): Promise<void> => {
    try {
      await api.krogerForget(item.itemId);
      delete state.kroger.items[item.itemId];
      save();
      redraw();
      openPicker(items, at, back);
      void refreshKroger(true);
    } catch {
      notify("Couldn't do that. Try again.");
    }
  };
  open(
    `${item.name} at ${storeName()}`,
    ...(items.length > 1 ? [el("p", { className: "count" }, `${at + 1} of ${items.length}`)] : []),
    form,
    said,
    anyBrand,
    results,
    ...(current?.chosen && !current.auto ? [button("wide", () => void forget(), "Back to the default: any brand")] : []),
    items.length > 1 ? button("link back", next, "Skip") : button("link back", back, "Back"),
  );
  void look(item.name);
}

/** The item sheet's row: what it is at the store, tap to pick. */
export function productField(entry: Entry, back: () => void): HTMLElement | null {
  if (!krogerList() || !entry.itemId || entry.id.startsWith("tmp")) return null;
  const info = state.kroger.items[entry.itemId];
  const label = info?.anyBrand ? `Any brand: ${info.product.description}` : info?.chosen ? info.product.description : "Pick one";
  const pick = (): void => openPicker([{ itemId: entry.itemId!, name: entry.name }], 0, back);
  return el("div", { className: "field" }, el("span", {}, `At ${storeName()}`), button("link", pick, label, `At ${storeName()}: ${label}. Change`));
}

// ---- Settings: the store, the list that shops there, the account. ----

/** What the Settings rows say. */
export function krogerSummary(): { store: string; list: string; account: string } {
  const s = state.kroger.status;
  return {
    store: s?.store?.name || "Not picked",
    list: state.lists.find((l) => l.id === s?.listId)?.name ?? "Not picked",
    account: s?.connected ? "Connected" : "Not connected",
  };
}

export function openKrogerStore(back: () => void): void {
  const now = state.kroger.status?.store;
  const zip = el("input", { type: "text", inputMode: "numeric", maxLength: 5, placeholder: "ZIP code", enterKeyHint: "search", autocomplete: "postal-code" });
  const form = el("form", { className: "newaisle" }, zip, el("button", { className: "link" }, "Find"));
  const said = el("p", { className: "count" }, "");
  const rows = el("ul", { className: "choices" });
  const pick = async (l: KLocation): Promise<void> => {
    try {
      state.kroger.status = await api.setKrogerStore({ locationId: l.locationId });
      save();
      void refreshKroger(true);
      back();
    } catch {
      said.textContent = "Couldn't save that. Try again.";
    }
  };
  form.onsubmit = async (event) => {
    event.preventDefault();
    zip.blur();
    said.textContent = "Looking";
    rows.replaceChildren();
    try {
      const { locations } = await api.krogerLocations(zip.value.trim());
      said.textContent = locations.length ? "" : "No stores near there.";
      rows.replaceChildren(
        ...locations.map((l) =>
          el("li", {}, Object.assign(
            button("choice", () => void pick(l), el("span", { className: "text" }, el("span", {}, l.name), el("small", {}, l.address))),
            { ariaPressed: String(l.locationId === now?.locationId) },
          )),
        ),
      );
    } catch (e) {
      said.textContent = e instanceof HttpError && e.status === 422 ? "Five digits, like 98683." : "Couldn't reach Kroger. Try again.";
    }
  };
  open(
    "Kroger store",
    ...(now ? [el("p", { className: "review" }, now.name, el("br"), el("small", {}, now.address))] : []),
    form,
    said,
    rows,
    button("link back", back, "Settings"),
  );
}

export function openKrogerList(back: () => void): void {
  const now = state.kroger.status?.listId;
  const pick = async (id: string): Promise<void> => {
    try {
      state.kroger.status = await api.setKrogerStore({ listId: id });
      save();
      void refreshKroger(true);
      back();
    } catch {
      notify("Couldn't save that. Try again.");
    }
  };
  open(
    "Shops at Kroger",
    el("ul", { className: "choices" }, ...state.lists.map((l) => el("li", {}, Object.assign(button("choice", () => void pick(l.id), l.name), { ariaPressed: String(l.id === now) })))),
    button("link back", back, "Settings"),
  );
}

export function openKrogerAccount(back: () => void): void {
  const s = state.kroger.status;
  const disconnect = async (): Promise<void> => {
    try {
      await api.krogerDisconnect();
      if (state.kroger.status) state.kroger.status.connected = false;
      save();
      openKrogerAccount(back);
    } catch {
      notify("Couldn't do that. Try again.");
    }
  };
  const url = s?.connectUrl ?? "";
  open(
    "Kroger account",
    ...(s?.connected
      ? [
          el("p", { className: "review" }, "Connected.", el("br"), el("small", {}, "Send to cart only fills your cart. You check out in the Fred Meyer app.")),
          button("wide danger", () => void disconnect(), "Disconnect"),
        ]
      : [
          el("p", { className: "review" }, "Not connected.", el("br"), el("small", {}, `Connect it once from your PC, with the tunnel to the G9 open: ${url}`)),
          el("a", { className: "wide", href: url, target: "_blank", rel: "noopener" }, "Open the connect page"),
        ]),
    button("link back", back, "Settings"),
  );
}
