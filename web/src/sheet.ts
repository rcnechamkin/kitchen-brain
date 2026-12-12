// The bottom sheet: one list line and the item itself, the pre-shop review,
// and the Kitchen sheet (rhythm, sets, this phone, a copy of everything).
import {
  addTo, bought, current, deleteAisle, deleteSet, editEntry, editItem, haveIt, moveEntry, newAisle, removeEntry, renameAisle, saveSet, setMe,
  shiftAisle, snooze,
} from "./actions";
import { button, el } from "./dom";
import { dots, every, keepsRunningOut, rhythmLine, why } from "./insight";
import { isTemp, state } from "./state";
import type { Aisle, Entry, ItemPatch, ItemStats, Staple } from "./types";

const dialog = el("dialog", { id: "sheet" });
document.body.append(dialog);
dialog.onclick = (event) => {
  if (event.target === dialog) close(); // tap outside
};
dialog.oncancel = (event) => (event.preventDefault(), close()); // Escape

/** Slide away, then close. */
export function close(): void {
  if (dialog.classList.contains("closing")) return;
  dialog.classList.add("closing");
  dialog.style.transform = "translateY(100%)";
  setTimeout(() => {
    dialog.close();
    dialog.classList.remove("closing");
    dialog.style.transform = "";
  }, 200);
}

/** Pull the sheet down by its head to dismiss it. */
function draggable(handle: HTMLElement): HTMLElement {
  handle.onpointerdown = (down) => {
    if ((down.target as Element).closest("button")) return;
    handle.setPointerCapture(down.pointerId);
    let pulled = 0;
    let speed = 0;
    let at = down.timeStamp;
    dialog.style.transition = "none";
    handle.onpointermove = (move) => {
      const next = Math.max(0, move.clientY - down.clientY);
      speed = (next - pulled) / Math.max(1, move.timeStamp - at);
      [pulled, at] = [next, move.timeStamp];
      dialog.style.transform = `translateY(${pulled}px)`;
    };
    handle.onpointerup = handle.onpointercancel = () => {
      handle.onpointermove = null;
      dialog.style.transition = "";
      if (pulled > dialog.offsetHeight / 3 || speed > 0.5) close();
      else dialog.style.transform = "";
    };
  };
  return handle;
}

const field = (label: string, control: HTMLElement, cls = ""): HTMLLabelElement =>
  el("label", { className: "field " + cls }, el("span", {}, label), control);

function select(options: [value: string, label: string][], value: string, onPick: (value: string) => void): HTMLSelectElement {
  const node = el("select", {}, ...options.map(([v, label]) => el("option", { value: v, selected: v === value }, label)));
  node.onchange = () => onPick(node.value);
  return node;
}

/** Closes the sheet after doing something that takes the row away. */
const closing = (label: string, act: () => void, cls = ""): HTMLButtonElement =>
  button("wide " + cls, () => (act(), close()), label);

interface ItemFacts {
  itemId: string;
  name: string;
  aisle: string;
  aislePos: number;
  staple: boolean;
  usualListId: string | null;
  usualQuantity: number;
}

/** A − n + control. */
function stepper(value: number, onChange: (next: number) => void, label: string): HTMLElement {
  const count = el("output", {}, String(value));
  const step = (by: number) => () => {
    const next = Math.min(99, Math.max(1, value + by));
    if (next === value) return;
    value = next;
    count.textContent = String(next);
    onChange(next);
  };
  return el("div", { className: "stepper" }, button("", step(-1), "−", "One fewer " + label), count, button("", step(1), "+", "One more " + label));
}

/** A text box and a button, for a new aisle's name. */
function newAisleForm(done: (aisle: Aisle) => void): HTMLFormElement {
  const name = el("input", { type: "text", maxLength: 40, placeholder: "New aisle", enterKeyHint: "done", autocapitalize: "sentences" });
  const form = el("form", { className: "newaisle" }, name, el("button", { className: "link" }, "Add"));
  form.onsubmit = (event) => {
    event.preventDefault();
    const aisle = newAisle(name.value);
    if (aisle) done(aisle);
  };
  return form;
}

/** Pick the aisle for one thing; a new one can be made here too. `back` returns to where it came from. */
export function openAislePicker(item: { itemId: string; name: string; aisle: string; aislePos: number }, back: () => void = close): void {
  const pick = (aisle: Aisle): void => {
    if (aisle.name !== item.aisle) editItem(item.itemId, item, { aisleId: aisle.id });
    item.aisle = aisle.name;
    back();
  };
  const rows = state.aisles.map((a) =>
    el("li", {}, Object.assign(button("choice", () => pick(a), a.name), { ariaPressed: String(a.name === item.aisle) })),
  );
  open(`Aisle for ${item.name}`, el("ul", { className: "choices" }, ...rows), newAisleForm(pick));
  dialog.querySelector<HTMLElement>('[aria-pressed="true"]')?.scrollIntoView({ block: "center" });
}

const inAisle = (aisle: Aisle): number => state.pantry.filter((s) => s.aisle === aisle.name).length;

/** Every aisle in store order; tap one to rename, move or delete it. */
export function openAisles(): void {
  const rows = state.aisles.map((a) => {
    const n = inAisle(a);
    return el("li", {}, button("choice", () => openAisle(a), a.name, `${a.name}, ${n} in the Pantry`), el("span", { className: "n" }, n ? String(n) : ""));
  });
  open("Aisles", el("p", { className: "count" }, "In the order you walk the store"), el("ul", { className: "choices" }, ...rows), newAisleForm(() => openAisles()));
}

function openAisle(stale: Aisle): void {
  const aisle = current(stale);
  if (!aisle) return openAisles();
  const other = aisle.name === "Other";
  const name = el("input", { type: "text", value: aisle.name, maxLength: 40, enterKeyHint: "done", disabled: other });
  name.onchange = () => {
    const ok = renameAisle(aisle, name.value);
    const now = current({ ...aisle, name: ok ? name.value.trim().replace(/\s+/g, " ") : aisle.name });
    if (ok && now) {
      dialog.querySelector("h3")!.textContent = now.name;
      stale = now;
    } else name.value = aisle.name;
  };
  const at = state.aisles.indexOf(aisle);
  const n = inAisle(aisle);
  const step = (by: -1 | 1) => () => (shiftAisle(stale, by), openAisle(stale));
  open(
    aisle.name,
    field("Name", name),
    el("p", { className: "count" }, `${at + 1} of ${state.aisles.length} in the store walk`),
    Object.assign(button("wide", step(-1), "Earlier in the store"), { disabled: at === 0 }),
    Object.assign(button("wide", step(1), "Later in the store"), { disabled: at === state.aisles.length - 1 }),
    ...(other
      ? []
      : [
          button("wide danger", () => (deleteAisle(stale), openAisles()), "Delete aisle"),
          el("p", { className: "count" }, n ? `${n === 1 ? "Its one thing goes" : `Its ${n} things go`} to Other.` : "Nothing in it."),
        ]),
    button("link back", openAisles, "All aisles"),
  );
}

/** Controls for the item itself; shared by list lines and pantry rows. */
function itemFields(item: ItemFacts, reopen: () => void = close): HTMLElement[] {
  const patch = (change: ItemPatch): void => editItem(item.itemId, item, change);

  const name = el("input", { type: "text", value: item.name, maxLength: 120, enterKeyHint: "done" });
  name.onchange = () => {
    const next = name.value.trim().replace(/\s+/g, " ");
    if (!next || next === item.name) return void (name.value = item.name);
    patch({ name: next });
    item.name = next;
    dialog.querySelector("h3")!.textContent = next;
  };
  const aisle = el("div", { className: "field" }, el("span", {}, "Aisle"), button("link", () => openAislePicker(item, reopen), item.aisle, `Aisle: ${item.aisle}. Change`));
  const store = select(
    [["", "Any store"], ...state.lists.map((l): [string, string] => [l.id, l.name])],
    item.usualListId ?? "",
    (id) => patch({ usualListId: id || null }),
  );
  const keep = el("input", { type: "checkbox", checked: item.staple, role: "switch" });
  keep.onchange = () => patch({ staple: keep.checked });
  const usual = stepper(item.usualQuantity, (usualQuantity) => patch({ usualQuantity }), "usually");

  return [
    field("Name", name),
    aisle,
    field("Usually from", store),
    el("div", { className: "field" }, el("span", {}, "Usually get"), usual),
    field("Keep in Pantry", keep),
  ];
}

export function open(title: string, ...body: Node[]): void {
  const headRow = draggable(el("div", { className: "sheethead" }, el("h3", {}, title), button("link", close, "Done")));
  dialog.replaceChildren(headRow, ...body);
  if (!dialog.open) dialog.showModal();
}

const usualOf = (itemId: string): number => state.pantry.find((s) => s.id === itemId)?.usualQuantity ?? 1;

export function openEntrySheet(entry: Entry): void {
  const howMany = stepper(entry.quantity, (quantity) => editEntry(entry, { quantity }), "");

  const note = el("input", { type: "text", value: entry.note ?? "", maxLength: 80, placeholder: "Brand, size", enterKeyHint: "done" });
  note.onchange = () => editEntry(entry, { note: note.value.trim() });

  const here = Object.keys(state.entries).find((id) => state.entries[id]?.includes(entry));
  const moves = state.lists.filter((l) => l.id !== here).map((l) => closing("Move to " + l.name, () => moveEntry(entry, l.id)));

  const item =
    entry.itemId && !isTemp(entry.id)
      ? itemFields(
          { ...entry, itemId: entry.itemId, staple: entry.staple ?? false, usualListId: entry.usualListId ?? null, usualQuantity: usualOf(entry.itemId) },
          () => openEntrySheet(entry),
        )
      : [el("p", { className: "lead" }, "More once it's saved.")];

  open(
    entry.name,
    el("div", { className: "field" }, el("span", {}, "How many"), howMany),
    field("Note", note),
    ...item,
    ...moves,
    closing("Remove from list", () => removeEntry(entry), "danger"),
  );
}

export function openStapleSheet(staple: Staple): void {
  open(
    staple.name,
    ...itemFields(
      { ...staple, itemId: staple.id, staple: staple.staple ?? true, usualListId: staple.usualListId ?? null, usualQuantity: staple.usualQuantity ?? 1 },
      () => openStapleSheet(staple),
    ),
    closing("Bought", () => bought(staple.id)),
  );
}

/** Before you go: one item at a time, need it or not. */
export function openReview(items: ItemStats[]): void {
  let added = 0;
  const step = (at: number): void => {
    const s = items[at];
    if (!s) {
      const said = added === 0 ? "All set." : `All set. ${added === 1 ? "One" : added} added.`;
      return open("Before you go", el("p", { className: "review" }, said));
    }
    const next = (act: () => void) => () => (act(), step(at + 1));
    const [first, second] = why(s);
    open(
      s.name,
      el("p", { className: "count" }, `${at + 1} of ${items.length}`),
      el("p", { className: "review" }, first, el("br"), el("small", {}, second)),
      dots(s),
      button("wide accent", next(() => (state.list && addTo(state.list, s.name), added++)), "Need it"),
      button("wide", next(() => haveIt(s.id)), "Have it"),
      button("wide", next(() => snooze(s.id)), "Not now"),
    );
  };
  step(0);
}

/** One line in the Kitchen sheet: a name, a sentence, and the dots. */
function historyRow(s: ItemStats, words: string): HTMLLIElement {
  const staple = state.pantry.find((p) => p.id === s.id);
  const end =
    keepsRunningOut(s) && staple
      ? [button("link", () => (editItem(s.id, staple, { usualQuantity: 2 }), openKitchen()), "Get 2", `Get 2 of ${s.name} each time`)]
      : s.recent?.length
        ? [dots(s)]
        : [];
  return el("li", { className: "hist" }, el("span", { className: "text" }, el("span", {}, s.name), el("small", {}, words)), ...end);
}

/** Rhythm, saved sets, what this phone is called, and a copy of everything. */
export function openKitchen(): void {
  const body: Node[] = [];
  const line = rhythmLine();
  body.push(el("p", { className: "review" }, line || "A few more trips and this fills in."));
  const runsOut = state.stats.filter((s) => s.ranOut >= 2).sort((a, b) => b.ranOut - a.ranOut).slice(0, 6);
  if (runsOut.length) {
    const said = (s: ItemStats): string =>
      `Ran out ${s.ranOut} times` + (s.daysWithout !== null && s.daysWithout >= 1 ? `, about ${Math.round(s.daysWithout)} days without` : "");
    body.push(el("h4", {}, "Runs out most"), el("ul", {}, ...runsOut.map((s) => historyRow(s, said(s)))));
  }
  const regular = state.stats.filter((s) => s.bought >= 3 && (s.usualGap ?? s.daysBetweenBuys) !== null);
  regular.sort((a, b) => (a.usualGap ?? a.daysBetweenBuys!) - (b.usualGap ?? b.daysBetweenBuys!));
  if (regular.length) body.push(el("h4", {}, "How often"), el("ul", {}, ...regular.map((s) => historyRow(s, every(s)))));

  body.push(el("h4", {}, "Sets"));
  body.push(
    state.sets.length
      ? el("ul", {}, ...state.sets.map((set) => el("li", { className: "hist" }, el("span", { className: "text" }, el("span", {}, set.name), el("small", {}, set.items.join(", "))), button("link", () => (deleteSet(set), openKitchen()), "Delete"))))
      : el("p", { className: "lead" }, "Save a list as a set to add it again in one tap."),
  );

  const me = el("input", { type: "text", value: state.me ?? "", maxLength: 30, placeholder: "Your name", enterKeyHint: "done" });
  me.onchange = () => setMe(me.value);
  body.push(el("h4", {}, "Aisles"), button("link", openAisles, "Add, rename or reorder aisles"));
  body.push(el("h4", {}, "This phone"), field("Name", me));
  body.push(el("a", { className: "wide", href: "/api/v1/export", download: "kitchen-export.json" }, "Download a copy of everything"));
  open("Kitchen", ...body);
}

/** First run: what this phone is called, so the other person sees who added what. */
export function askWho(): void {
  setMe(""); // asked once; Done without a name is a skip
  const name = el("input", { type: "text", maxLength: 30, placeholder: "Your name", enterKeyHint: "done", autocapitalize: "words" });
  const done = (): void => {
    setMe(name.value);
    close();
  };
  const form = el("form", {}, field("Name", name), button("wide accent", done, "Save"));
  form.onsubmit = (event) => (event.preventDefault(), done());
  open("Whose phone is this?", el("p", { className: "review" }, "So the other phone can show who added what."), form);
}

/** Name the open items as a set. */
export function askSetName(items: string[]): void {
  const name = el("input", { type: "text", maxLength: 60, placeholder: "Taco night", enterKeyHint: "done", autocapitalize: "sentences" });
  const done = (): void => {
    if (!name.value.trim()) return name.focus();
    saveSet(name.value, items);
    close();
  };
  const form = el("form", {}, field("Name", name), button("wide accent", done, "Save"));
  form.onsubmit = (event) => (event.preventDefault(), done());
  open("Save as a set", el("p", { className: "review" }, items.join(", ")), form);
  name.focus();
}
