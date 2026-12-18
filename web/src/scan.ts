// Photo receipts on the phone: take or choose a photo, send it (queued first, so no signal is fine),
// follow its reading, then check it line by line before anything changes. See docs/receipts-photo-api.md.
import { api, HttpError } from "./api";
import { button, el } from "./dom";
import { notify } from "./notice";
import { dollars, storeName } from "./receipt-lines";
import { prepare } from "./scan-prep";
import { createQueue, idbStore } from "./scan-queue";
import * as R from "./scan-review";
import { close, open } from "./sheet";
import { state } from "./state";
import { sync } from "./sync";
import type { ScanView } from "./types";

const queue = createQueue(idbStore());
let onChange: () => void = () => {};
queue.onChange = () => onChange();
queue.onDropped = (_id, message) => notify(message);

/** App start, coming back online, coming back to the app, a photo just taken. */
export function flushScans(): void {
  void queue.flush().catch(() => {});
}

// ---------------------------------------------------------------------------
// The Kitchen sheet's part: the buttons and the scans in progress.
// ---------------------------------------------------------------------------

function picker(capture: boolean, taken: (f: File) => void): HTMLInputElement {
  const input = el("input", { type: "file", accept: "image/*", hidden: true });
  if (capture) input.setAttribute("capture", "environment");
  input.onchange = () => {
    const f = input.files?.[0];
    input.value = "";
    if (f) taken(f);
  };
  return input;
}

async function take(file: File): Promise<void> {
  try {
    const blob = await prepare(file);
    await queue.add(blob); // saved on the phone first
    notify("Photo saved. Sending it.");
    flushScans();
  } catch {
    notify("Couldn't keep that photo. Try again.");
  }
}

/** "Scan a receipt" (and the scans in progress) for the Kitchen sheet; empty when the server has no capture. */
export function scanSection(back: () => void): HTMLElement {
  const root = el("div");
  const rows = el("ul");
  let enabled: boolean | null = null;
  let scans: ScanView[] = [];
  let timer = 0;

  const draw = async (): Promise<void> => {
    const waiting = await queue.waiting().catch(() => []);
    const items: HTMLElement[] = waiting.map((w) => {
      const f = queue.progress.get(w.id);
      const word = f === undefined ? "Waiting for a connection" : `Sending ${Math.round(f * 100)}%`;
      return el("li", { className: "hist" }, el("span", { className: "text" }, el("span", {}, "Receipt from the photo"), el("small", {}, word)));
    });
    for (const s of scans) {
      const row = el("li", { className: "hist" }, el("span", { className: "text" }, el("span", {}, "Receipt from the photo"), el("small", {}, R.stateWord(s.state))));
      if (s.state === "ready") row.append(button("link", () => openScanReview(s, back), "Check"));
      else if (s.state === "failed") row.append(button("link", () => openFailed(s, back), "Options"));
      items.push(row);
    }
    rows.replaceChildren(...items);
  };

  const poll = async (): Promise<void> => {
    if (!root.isConnected) return; // the sheet moved on
    try {
      scans = (await api.scans()).scans.filter((s) => s.state !== "discarded" && s.state !== "confirmed");
    } catch {
      /* offline: what is queued still shows */
    }
    await draw();
    const busy = scans.some((s) => s.state === "queued" || s.state === "reading" || s.state === "extracting") || (await queue.waiting().catch(() => [])).length > 0;
    if (busy) timer = window.setTimeout(() => void poll(), 1500);
  };
  onChange = () => void draw();
  queue.onSent = () => {
    clearTimeout(timer);
    void poll();
  };

  void api
    .capture()
    .then((c) => {
      enabled = c.enabled;
      if (!enabled) return;
      const shoot = picker(true, (f) => void take(f).then(() => poll()));
      const choose = picker(false, (f) => void take(f).then(() => poll()));
      root.prepend(shoot, choose, button("wide", () => shoot.click(), "Scan a receipt"), button("wide", () => choose.click(), "Choose a photo"));
      void poll();
    })
    .catch(() => {
      // Offline or an old server: no new scans, but a photo already queued still shows.
      void poll();
    });
  root.append(rows);
  return root;
}

function openFailed(s: ScanView, back: () => void): void {
  open(
    "Couldn't read it",
    el("p", { className: "review" }, s.error ?? "That photo didn't read. A flat, well lit one works best."),
    button("wide accent", () => (close(), flushPickAgain(back)), "Try again with a new photo"),
    button("wide", () => void api.discardScan(s.id).then(back, () => notify("Couldn't discard that. Try again.")), "Discard"),
    button("link back", back, "Back"),
  );
}

function flushPickAgain(back: () => void): void {
  const shoot = picker(true, (f) => void take(f));
  document.body.append(shoot);
  shoot.click();
  back();
}

// ---------------------------------------------------------------------------
// The review: one sheet, redrawn after every change. Nothing is sent until Confirm.
// ---------------------------------------------------------------------------

export function openScanReview(view: ScanView, back: () => void): void {
  if (!view.proposal) return notify("That one isn't ready yet.");
  let r = R.start(view.proposal);
  const draw = (): void => drawReview(view, r, (next, said) => {
    r = next;
    if (said) notify(said, () => ((r = R.undo(r)), draw()));
    draw();
  }, back);
  draw();
}

type Apply = (next: R.Review, said?: string) => void;

function drawReview(view: ScanView, r: R.Review, apply: Apply, back: () => void): void {
  const p = r.proposal;
  const pr = R.problems(r);
  const body: Node[] = [];

  // Store and day: asked for when the photo did not give them.
  const stores = state.lists.map((l) => [R.retailerKey(l.name) ?? "", l.name] as [string, string]).filter(([k]) => k);
  const known = new Set(stores.map(([k]) => k));
  if (r.retailer && !known.has(r.retailer)) stores.push([r.retailer, storeName(r.retailer)]);
  const pick = el("select", {}, el("option", { value: "" }, "Pick a store"), ...stores.map(([k, n]) => el("option", { value: k, selected: k === r.retailer }, n)), el("option", { value: "__other" }, "Another store"));
  pick.onchange = () => {
    if (pick.value === "__other") return openOtherStore(view, r, apply, back);
    apply(R.setStore(r, pick.value || null));
  };
  const day = el("input", { type: "date", value: r.purchasedAt ?? "", max: new Date().toISOString().slice(0, 10) });
  day.onchange = () => apply(R.setDay(r, day.value || null));
  body.push(
    el("div", { className: "field" }, el("span", {}, "Store"), pick),
    el("div", { className: "field" }, el("span", {}, "Day"), day),
    el("p", { className: "count" }, `${p.lines.length} lines` + (p.totalCents !== null ? ` · total ${dollars(p.totalCents)}` : "")),
  );
  if (p.sameTrip) body.push(el("p", { className: "review" }, `Looks like the ${dayWord(p.sameTrip.purchasedAt)} ${storeName(p.sameTrip.retailer)} trip already logged. Confirming adds nothing twice.`));
  for (const n of pr.notes) body.push(el("p", { className: "review" }, n));
  if (pr.needs.length) body.push(el("p", { className: "review" }, `Pick the ${pr.needs.join(" and the ")} to go on.`));

  const rows = R.ordered(r).map((s) => lineRow(s, () => openLine(view, r, s, apply, back)));
  body.push(el("ul", {}, ...rows));

  const blocked = pr.needs.length > 0;
  const go = button("wide accent", () => void confirm(view, r), R.confirmLabel(r));
  go.disabled = blocked;
  body.push(go, button("wide", () => void discard(view, back), "Discard photo"), button("link back", back, "Back"));
  open("Check the receipt", ...body);
}

function dayWord(iso: string): string {
  return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "America/Los_Angeles" });
}

function describe(c: R.Choice | null): string {
  if (!c) return "Check";
  return c.action === "item" ? c.itemName : c.action === "ignore" ? "Not an item" : `New: ${c.itemName}`;
}

function lineRow(s: R.Shown, onTap: () => void): HTMLElement {
  const facts = [s.quantity > 1 ? `${s.quantity} x` : "", s.line.size, s.priceCents === null ? "" : dollars(s.priceCents), s.line.flags.includes("price") ? "price?" : ""].filter(Boolean).join(" · ");
  const row = el("li", { className: "hist" }, el("span", { className: "text" }, el("span", {}, s.name), el("small", {}, facts)));
  const word = s.settled ? describe(s.choice) : s.choice ? `Check · ${describe(s.choice)}` : "Check";
  row.append(button("link", onTap, word, `${s.name}: ${word}`));
  return row;
}

function openOtherStore(view: ScanView, r: R.Review, apply: Apply, back: () => void): void {
  const name = el("input", { type: "text", maxLength: 40, placeholder: "Store name", enterKeyHint: "done" });
  const done = (): void => {
    const k = R.retailerKey(name.value);
    if (!k) return name.focus();
    apply(R.setStore(r, k));
  };
  const form = el("form", {}, el("label", { className: "field" }, el("span", {}, "Store"), name), button("wide accent", done, "Use it"));
  form.onsubmit = (e) => (e.preventDefault(), done());
  open("Another store", form, button("link back", () => drawReview(view, r, apply, back), "Back"));
  name.focus();
}

function openLine(view: ScanView, r: R.Review, s: R.Shown, apply: Apply, back: () => void): void {
  const again = (): void => drawReview(view, r, apply, back);
  const l = s.line;
  const items: Node[] = [el("p", { className: "review" }, l.raw)];
  const notes: string[] = [];
  if (l.flags.includes("model")) notes.push("Suggested by the helper");
  if (l.flags.includes("price")) notes.push("The price may be misread");
  if (l.flags.includes("name")) notes.push("The name may be misread");
  if (l.onList) notes.push(`On the ${l.onList.list} list: confirming ticks it`);
  if (notes.length) items.push(el("p", { className: "lead" }, notes.join(" · ")));
  if (s.choice?.action === "item" || s.choice?.action === "new") {
    const remember = el("input", { type: "checkbox", role: "switch", checked: Boolean(r.edits[l.n]?.remember) });
    remember.onchange = () => apply(R.setRemember(r, l.n, remember.checked));
    if (s.choice.action === "item") items.push(el("label", { className: "field" }, el("span", {}, "Remember this next time"), remember));
  }
  items.push(
    button("wide accent", () => openChange(view, r, s, apply, back), "Change item"),
    button("wide", () => apply(R.ignoreLine(r, l.n), "Not an item"), "Not an item"),
    button("wide", () => openNew(view, r, s, apply, back), "New item"),
    button("wide", () => openFix(view, r, s, apply, back), "Fix name, price or number"),
  );
  if (s.edited) items.push(button("wide", () => apply(R.resetLine(r, l.n), "Line reset"), "Reset line"));
  open(s.name, ...items, button("link back", again, "Back"));
}

function openChange(view: ScanView, r: R.Review, s: R.Shown, apply: Apply, back: () => void): void {
  const results = el("div");
  const choose = (id: string, name: string): void => apply(R.chooseItem(r, s.line.n, id, name), name);
  const show = (found: { id: string; name: string }[]): void => {
    const seen = new Set<string>();
    const all = [...s.line.candidates, ...found].filter((c) => !seen.has(c.id) && seen.add(c.id));
    results.replaceChildren(...all.map((c) => button("wide", () => choose(c.id, c.name), c.name)));
  };
  show([]);
  const q = el("input", { type: "search", placeholder: "Find an item", maxLength: 60, autocapitalize: "none" });
  let t = 0;
  q.oninput = () => {
    clearTimeout(t);
    t = window.setTimeout(() => void api.receiptItems(q.value.trim()).then((x) => show(x.items), () => {}), 200);
  };
  open(`${s.name}: which item?`, q, results, button("link back", () => openLine(view, r, s, apply, back), "Back"));
  void api.receiptItems("").then((x) => show(x.items), () => {});
  q.focus();
}

function openNew(view: ScanView, r: R.Review, s: R.Shown, apply: Apply, back: () => void): void {
  const name = el("input", { type: "text", value: s.line.name.toLowerCase().replace(/^./, (c) => c.toUpperCase()), maxLength: 120, enterKeyHint: "done" });
  const done = (): void => {
    if (!name.value.trim()) return name.focus();
    apply(R.newItem(r, s.line.n, name.value), `New: ${name.value.trim()}`);
  };
  const form = el("form", {}, el("label", { className: "field" }, el("span", {}, "Name"), name), button("wide accent", done, "Add it"));
  form.onsubmit = (e) => (e.preventDefault(), done());
  open("New item", form, button("link back", () => openLine(view, r, s, apply, back), "Back"));
}

function openFix(view: ScanView, r: R.Review, s: R.Shown, apply: Apply, back: () => void): void {
  const name = el("input", { type: "text", value: s.name, maxLength: 120 });
  const qty = el("input", { type: "number", min: "1", max: "99", value: String(s.quantity), inputMode: "numeric" });
  const price = el("input", { type: "text", value: s.priceCents === null ? "" : (s.priceCents / 100).toFixed(2), inputMode: "decimal", placeholder: "0.00" });
  const done = (): void => {
    const cents = R.parsePrice(price.value);
    if (cents === undefined) return price.focus();
    const q = Math.min(99, Math.max(1, Math.round(Number(qty.value) || 1)));
    apply(R.fixLine(r, s.line.n, { name: name.value.trim() || s.line.name, quantity: q, priceCents: cents }), "Line changed");
  };
  const form = el(
    "form",
    {},
    el("label", { className: "field" }, el("span", {}, "Name"), name),
    el("label", { className: "field" }, el("span", {}, "How many"), qty),
    el("label", { className: "field" }, el("span", {}, "Price"), price),
    button("wide accent", done, "Save"),
  );
  form.onsubmit = (e) => (e.preventDefault(), done());
  open("Fix the line", form, button("link back", () => openLine(view, r, s, apply, back), "Back"));
}

async function confirm(view: ScanView, r: R.Review): Promise<void> {
  try {
    const res = await api.confirmScan(view.id, R.confirmBody(r));
    close();
    notify(
      R.resultWords(res),
      res.duplicate
        ? undefined
        : () =>
            void api
              .undoReceipt(res.receiptId)
              .then(() => (notify("Taken back."), sync()))
              .catch(() => notify("Couldn't take that back. Try again.")),
    );
    void sync(); // lists and Pantry changed on the server
  } catch (e) {
    notify(e instanceof HttpError && e.detail ? e.detail : "Couldn't save that. Try again.");
  }
}

async function discard(view: ScanView, back: () => void): Promise<void> {
  try {
    await api.discardScan(view.id);
    notify("Photo discarded.");
    back();
  } catch {
    notify("Couldn't discard that. Try again.");
  }
}

