// The bottom sheet: one list line and the item itself, the pre-shop review,
// and the Kitchen sheet (rhythm, sets, this phone, a copy of everything).
import {
  addTo, bought, current, currentCategory, currentStore, deleteAisle, deleteCategory, deleteSet, deleteStore, editEntry, editItem, haveIt, mainStore,
  makeMain, moveEntry, newAisle, newCategory, newStore, removeEntry, renameAisle, renameCategory, renameStore, saveSet, setAisleCategory, setMe,
  setKey, setSetting, shiftAisle, shiftCategory, shiftStore, snooze, sortPantry, toggleStoreShown,
} from "./actions";
import { alertsOn, alertsStart, alertsStop, alertsWork } from "./alerts";
import { api } from "./api";
import { kern } from "./kern";
import { openGemmy } from "./me";
import { krogerOn, krogerSummary, openKrogerAccount, openKrogerList, openKrogerStore, productField } from "./kroger";
import { notify } from "./notice";
import { openReceipts, receiptsWaiting } from "./receipts";
import { scanSection } from "./scan";
import { button, chevron, el } from "./dom";
import { dots, every, keepsRunningOut, rhythmLine, why } from "./insight";
import { DEFAULTS, isTemp, state } from "./state";
import { flipStore, storesLabel, usualStores } from "./stores";
import { sync } from "./sync";
import type { Aisle, Category, Entry, ItemPatch, ItemStats, ListSummary, PantrySort, Settings, Staple } from "./types";

const dialog = el("dialog", { id: "sheet", tabIndex: -1 });
dialog.setAttribute("aria-labelledby", "sheettitle");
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

export const field = (label: string, control: HTMLElement, cls = ""): HTMLLabelElement =>
  el("label", { className: "field " + cls }, el("span", {}, label), control);

/** A box to type in, in a form: its name above it. */
export const boxed = (label: string, control: HTMLElement): HTMLElement => el("label", { className: "boxed" }, el("span", {}, label), control);

/** "Alert this phone", where it's wanted: next to setting a timer, and in Gemmy's settings. */
export function alertSwitch(label: string): HTMLElement[] {
  if (!alertsWork()) return [];
  const box = el("input", { type: "checkbox", checked: alertsOn() });
  box.onchange = () => {
    box.disabled = true;
    void (box.checked ? alertsStart() : alertsStop().then(() => null)).then((why) => {
      if (why) notify(why);
      box.checked = alertsOn();
      box.disabled = false;
    });
  };
  return [field(label, box)];
}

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
  categoryId?: string | null;
  staple: boolean;
  /** Its usual stores; [] = any store. */
  usualListIds: string[];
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

/** Pick the stores a thing can be bought at: any store, or one or more. The first one
 *  picked is where "out" files it; it shows on the others' lists too. */
export function openStorePicker(item: ItemFacts, back: () => void = close): void {
  const set = (ids: string[]): void => {
    editItem(item.itemId, item, { usualListIds: ids });
    item.usualListIds = ids;
    openStorePicker(item, back);
  };
  const ids = item.usualListIds.filter((id) => state.lists.some((l) => l.id === id));
  const choice = (label: string, on: boolean, act: () => void): HTMLLIElement =>
    el("li", {}, Object.assign(button("choice", act, label), { ariaPressed: String(on) }));
  const first = state.lists.find((l) => l.id === ids[0]);
  open(
    `${item.name} from`,
    el("ul", { className: "choices" },
      choice("Any store", !ids.length, () => set([])),
      ...state.lists.map((l) => choice(l.name, ids.includes(l.id), () => set(flipStore(ids, l.id)))),
    ),
    el("p", { className: "count" }, first ? (ids.length > 1 ? `Goes on ${first.name}'s list. Shows at the others too.` : `Goes on ${first.name}'s list.`) : "Shows at every store."),
    button("link back", back, "Back"),
  );
}

/** Every aisle in store order; tap one to rename, move or delete it. */
export function openAisles(back?: () => void): void {
  aislesBack = back;
  const rows = state.aisles.map((a) => {
    const n = inAisle(a);
    return el("li", {}, ...opens(a.name, n ? String(n) : "", `${a.name}, ${n} in the Pantry`, () => openAisle(a)));
  });
  open(
    "Aisles",
    el("p", { className: "count" }, "In the order you walk the store"),
    el("ul", { className: "choices" }, ...rows),
    newAisleForm(() => openAisles(back)),
    ...(back ? [button("link back", back, "Settings")] : []),
  );
}
/** Where "All aisles" ends up going back to from there. */
let aislesBack: (() => void) | undefined;
const allAisles = (): void => openAisles(aislesBack);

function openAisle(stale: Aisle): void {
  const aisle = current(stale);
  if (!aisle) return allAisles();
  const fixed = aisle.name === "Other";
  const name = el("input", { type: "text", value: aisle.name, maxLength: 40, enterKeyHint: "done", disabled: fixed });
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
  const other = state.categories.find((c) => c.name === "Other");
  const category = select(
    state.categories.map((c): [string, string] => [c.id, c.name]),
    aisle.categoryId ?? other?.id ?? "",
    (id) => setAisleCategory(stale, id === other?.id ? null : id),
  );
  open(
    aisle.name,
    field("Name", name),
    ...(state.categories.length ? [field("Category", category)] : []),
    el("p", { className: "count" }, `${at + 1} of ${state.aisles.length} in the store walk`),
    Object.assign(button("wide", step(-1), "Earlier in the store"), { disabled: at === 0 }),
    Object.assign(button("wide", step(1), "Later in the store"), { disabled: at === state.aisles.length - 1 }),
    ...(fixed
      ? []
      : [
          button("wide danger", () => (deleteAisle(stale), allAisles()), "Delete aisle"),
          el("p", { className: "count" }, n ? `${n === 1 ? "Its one thing goes" : `Its ${n} things go`} to Other.` : "Nothing in it."),
        ]),
    button("link back", allAisles, "All aisles"),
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
  const kind = categoryOf(item);
  const category = el("div", { className: "field" }, el("span", {}, "Category"), button("link", () => openCategoryPicker(item, reopen), kind, `Category: ${kind}. Change`));
  const where = storesLabel(item.usualListIds, state.lists);
  const store = el("div", { className: "field" }, el("span", {}, "Usually from"), button("link", () => openStorePicker(item, reopen), where, `Usually from: ${where}. Change`));
  const keep = el("input", { type: "checkbox", checked: item.staple, role: "switch" });
  keep.onchange = () => patch({ staple: keep.checked });
  const usual = stepper(item.usualQuantity, (usualQuantity) => patch({ usualQuantity }), "usually");

  return [
    field("Name", name),
    aisle,
    ...(state.categories.length ? [category] : []),
    store,
    el("div", { className: "field" }, el("span", {}, "Usually get"), usual),
    field("Keep in Pantry", keep),
  ];
}

/** Put a sheet up, or change what the open one shows. Returns its heading, for `showing`. */
export function open(title: string, ...body: Node[]): HTMLElement {
  // In the Gemmy place the way out is at the top left, like its own screens.
  const left = state.view === "kern";
  const out = button("link" + (left ? " shut" : ""), close, "Close"); // every sheet: "Done" is for things you did
  const headRow = draggable(el("div", { className: "sheethead" }, ...(left ? [out, el("h3", { id: "sheettitle" }, title)] : [el("h3", { id: "sheettitle" }, title), out])));
  const same = dialog.querySelector("h3")?.textContent === title;
  dialog.replaceChildren(headRow, ...body);
  if (!dialog.open) {
    dialog.showModal();
    dialog.focus({ preventScroll: true });
  }
  if (!same) dialog.scrollTop = 0; // another sheet starts at its top; the same one redrawn stays put
  return headRow;
}

/** Whether that sheet is still what's up (an answer from the network can come after it's gone). */
export const showing = (heading: HTMLElement): boolean => dialog.contains(heading);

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
          { ...entry, itemId: entry.itemId, staple: entry.staple ?? false, usualListIds: usualStores(entry), usualQuantity: usualOf(entry.itemId) },
          () => openEntrySheet(entry),
        )
      : [el("p", { className: "lead" }, "More once it's saved.")];

  const product = productField(entry, () => openEntrySheet(entry));
  open(
    entry.name,
    el("div", { className: "field" }, el("span", {}, "How many"), howMany),
    field("Note", note),
    ...(product ? [product] : []),
    ...item,
    ...moves,
    closing("Remove from list", () => removeEntry(entry), "danger"),
  );
}

/** The category an item shows under: its own, else its aisle's, else Other. */
function categoryOf(item: { itemId: string; aisle: string; categoryId?: string | null }): string {
  const own = item.categoryId ?? state.pantry.find((s) => s.id === item.itemId)?.categoryId;
  const id = own ?? state.aisles.find((a) => a.name === item.aisle)?.categoryId;
  return state.categories.find((c) => c.id === id)?.name ?? "Other";
}

/** Pick an item's category, or let it follow its aisle again. */
export function openCategoryPicker(item: ItemFacts, back: () => void = close): void {
  const own = item.categoryId ?? state.pantry.find((s) => s.id === item.itemId)?.categoryId ?? null;
  const aisle = state.aisles.find((a) => a.name === item.aisle);
  const fromAisle = state.categories.find((c) => c.id === aisle?.categoryId)?.name ?? "Other";
  const pick = (id: string | null): void => {
    if (id !== own) editItem(item.itemId, item, { categoryId: id });
    item.categoryId = id;
    back();
  };
  const rows = [
    el("li", {}, Object.assign(button("choice", () => pick(null), `Same as ${item.aisle} (${fromAisle})`), { ariaPressed: String(own === null) })),
    ...state.categories.map((c) => el("li", {}, Object.assign(button("choice", () => pick(c.id), c.name), { ariaPressed: String(c.id === own) }))),
  ];
  const form = newNameForm("New category", (name) => {
    const made = newCategory(name);
    if (made) pick(made.id);
  });
  open(`Category for ${item.name}`, el("ul", { className: "choices" }, ...rows), form);
}

const inCategory = (c: Category): number => state.pantry.filter((s) => s.category === c.name).length;

/** Every category in Pantry order; tap one to rename, move or delete it. */
export function openCategories(back?: () => void): void {
  const again = (): void => openCategories(back);
  const rows = state.categories.map((c) => {
    const n = inCategory(c);
    return el("li", {}, ...opens(c.name, n ? String(n) : "", `${c.name}, ${n} in the Pantry`, () => openCategory(c, again)));
  });
  open(
    "Categories",
    el("p", { className: "count" }, "The same in every store"),
    el("ul", { className: "choices" }, ...rows),
    newNameForm("New category", (name) => (newCategory(name), again())),
    ...(back ? [button("link back", back, "Settings")] : []),
  );
}

function openCategory(stale: Category, back: () => void): void {
  const category = currentCategory(stale);
  if (!category) return back();
  const fixed = category.name === "Other";
  const name = el("input", { type: "text", value: category.name, maxLength: 40, enterKeyHint: "done", disabled: fixed });
  name.onchange = () => {
    if (renameCategory(category, name.value)) {
      dialog.querySelector("h3")!.textContent = category.name;
    } else name.value = category.name;
  };
  const at = state.categories.indexOf(category);
  const n = inCategory(category);
  const aisles = state.aisles.filter((a) => a.categoryId === category.id).map((a) => a.name);
  const step = (by: -1 | 1) => () => (shiftCategory(category, by), openCategory(category, back));
  open(
    category.name,
    field("Name", name),
    el("p", { className: "count" }, `${at + 1} of ${state.categories.length} in the Pantry`),
    ...(aisles.length ? [el("p", { className: "review" }, el("small", {}, "From the aisles: " + aisles.join(", ")))] : []),
    Object.assign(button("wide", step(-1), "Earlier in the Pantry"), { disabled: at === 0 }),
    Object.assign(button("wide", step(1), "Later in the Pantry"), { disabled: at === state.categories.length - 1 }),
    ...(fixed
      ? []
      : [
          button("wide danger", () => (deleteCategory(category), back()), "Delete category"),
          el("p", { className: "count" }, n ? `${n === 1 ? "Its one thing goes" : `Its ${n} things go`} to Other.` : "Nothing in it."),
        ]),
    button("link back", back, "All categories"),
  );
}

/** A text box and an Add button. */
function newNameForm(placeholder: string, done: (name: string) => void): HTMLFormElement {
  const name = el("input", { type: "text", maxLength: 40, placeholder, enterKeyHint: "done", autocapitalize: "words" });
  const form = el("form", { className: "newaisle" }, name, el("button", { className: "link" }, "Add"));
  form.onsubmit = (event) => {
    event.preventDefault();
    if (name.value.trim()) done(name.value);
  };
  return form;
}

/** The store tabs: which this phone shows, which is the main one, and their order. */
export function openStores(back?: () => void): void {
  const again = (): void => openStores(back);
  const rows = state.lists.map((l) => {
    const hidden = state.settings.hiddenStores.includes(l.id);
    const tag = l.main ? "Main" : hidden ? "Hidden" : "";
    return el("li", {}, ...opens(l.name, tag, l.name + (tag ? `, ${tag.toLowerCase()}` : ""), () => openStore(l, again)));
  });
  open(
    "Stores",
    el("p", { className: "count" }, "In the order they show"),
    el("ul", { className: "choices" }, ...rows),
    newNameForm("New store", (name) => (newStore(name), again())),
    ...(back ? [button("link back", back, "Settings")] : []),
  );
}

function openStore(stale: ListSummary, back: () => void): void {
  const store = currentStore(stale);
  if (!store) return back();
  const name = el("input", { type: "text", value: store.name, maxLength: 40, enterKeyHint: "done", autocapitalize: "words" });
  name.onchange = () => {
    if (renameStore(store, name.value)) dialog.querySelector("h3")!.textContent = store.name;
    else name.value = store.name;
  };
  const shown = el("input", { type: "checkbox", checked: !state.settings.hiddenStores.includes(store.id), role: "switch" });
  shown.onchange = () => toggleStoreShown(store.id);
  const at = state.lists.indexOf(store);
  const open_ = (state.entries[store.id] ?? []).filter((e) => !e.checked).length;
  const main = mainStore();
  const step = (by: -1 | 1) => () => (shiftStore(store, by), openStore(store, back));
  open(
    store.name,
    field("Name", name),
    field("Show on this phone", shown),
    el("p", { className: "count" }, `Tab ${at + 1} of ${state.lists.length}`),
    Object.assign(button("wide", step(-1), "Earlier"), { disabled: at === 0 }),
    Object.assign(button("wide", step(1), "Later"), { disabled: at === state.lists.length - 1 }),
    ...(store.main
      ? [el("p", { className: "review" }, el("small", {}, "Your main store. Things go here unless they have their own store."))]
      : [
          button("wide", () => (makeMain(store), openStore(store, back)), "Make this the main store"),
          button("wide danger", () => (deleteStore(store), back()), "Delete store"),
          el("p", { className: "count" }, open_ ? `${open_ === 1 ? "Its one thing goes" : `Its ${open_} things go`} to ${main?.name ?? "the main store"}.` : "Nothing on it."),
        ]),
    button("link back", back, "All stores"),
  );
}

/** A switch row for one of this phone's on/off settings. */
function toggle(label: string, key: { [K in keyof Settings]: Settings[K] extends boolean ? K : never }[keyof Settings]): HTMLLabelElement {
  const box = el("input", { type: "checkbox", checked: state.settings[key], role: "switch" });
  box.onchange = () => setSetting(key, box.checked);
  return field(label, box);
}

function ago(ms: number): string {
  if (!ms) return "Not yet";
  const mins = Math.round((Date.now() - ms) / 60_000);
  return mins < 1 ? "Just now" : mins < 60 ? `${mins} min ago` : mins < 1440 ? `${Math.round(mins / 60)} hr ago` : new Date(ms).toLocaleDateString("en", { month: "long", day: "numeric" });
}

function opens(label: string, end: string, said: string, go: () => void): Node[] {
  const b = button("choice", go, el("span", { className: "g" }, label), said);
  b.append(...(end ? [el("span", { className: "state" }, end)] : []), chevron());
  return [b];
}

/** A row that opens another sheet, with a count at the end. */
const opener = (label: string, count: string, go: () => void): HTMLLIElement => {
  return el("li", {}, ...opens(label, count, `${label}, ${count}`, go));
};

/** This phone's choices, the household's stores, aisles and categories, and the data. */
export function openSettings(): void {
  const again = (): void => openSettings();
  const me = el("input", { type: "text", value: state.me ?? "", maxLength: 30, placeholder: "Your name", enterKeyHint: "done", autocapitalize: "words" });
  me.onchange = () => setMe(me.value);
  const theme = select([["system", "Match phone"], ["light", "Light"], ["dark", "Dark"]], state.settings.theme, (v) => setSetting("theme", v as Settings["theme"]));
  const size = select([["standard", "Standard"], ["large", "Large"]], state.settings.textSize, (v) => setSetting("textSize", v as Settings["textSize"]));
  const openTo = select([["home", "Home"], ["last", "Where I left off"], ["list", "List"], ["pantry", "Pantry"], ["tonight", "Dinner"]], state.settings.openTo, (v) => setSetting("openTo", v as Settings["openTo"]));
  const key = el("input", { type: "password", value: state.key, maxLength: 200, placeholder: state.locked ? "Needed" : "Not set", autocomplete: "off", autocapitalize: "none", enterKeyHint: "done" });
  key.onchange = () => setKey(key.value);
  const download = button("wide", () => {
    void api.exportFile().then((blob) => {
      const url = URL.createObjectURL(blob);
      el("a", { href: url, download: "kitchen-export.json" }).click();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
    }).catch(() => (download.textContent = "Couldn't download. Try again."));
  }, "Download a copy of everything");
  const gemmy: Node[] = kern.origin
    ? [el("ul", { className: "choices" }, opener("Gemmy settings", !kern.token ? "Not paired" : kern.off ? "Switched off" : "Memory, connections", () => (close(), openGemmy())))]
    : [];
  const group = select([["az", "A to Z"], ["aisle", "Aisle"], ["category", "Category"]], state.pantrySort, (v) => sortPantry(v as PantrySort));
  const waiting = state.queue.length;
  const syncLine = el("p", { className: "count" }, !state.online ? `Offline${waiting ? `, ${waiting} to send` : ""}` : waiting ? `${waiting} to send` : `Synced ${ago(state.syncedAt).toLowerCase()}`);
  const syncNow = button("wide", () => {
    syncLine.textContent = "Syncing…";
    void sync().then(() => {
      syncLine.textContent = state.online ? (state.queue.length ? `${state.queue.length} to send` : "Synced just now") : "Offline";
    });
  }, "Sync now");
  const reset = Object.assign(
    button("wide danger", () => {
      // Kitchen Brain has no copy of the Gemmy pairing or chats, so they stay.
      for (const key of Object.keys(localStorage)) if (key.startsWith("k2:") && !/^k2:(settings|me|kern.*|gemmy.*)$/.test(key)) localStorage.removeItem(key);
      location.reload();
    }, "Reload everything"),
    { disabled: waiting > 0 },
  );
  const k = krogerSummary();
  const krogerPart: Node[] = krogerOn()
    ? [
        el("h4", {}, "Kroger"),
        el(
          "ul",
          { className: "choices" },
          opener("Store", k.store, () => openKrogerStore(again)),
          opener("Its list", k.list, () => openKrogerList(again)),
          opener("Account", k.account, () => openKrogerAccount(again)),
        ),
      ]
    : [];
  const shownCount = state.lists.length - state.settings.hiddenStores.filter((id) => state.lists.some((l) => l.id === id)).length;
  open(
    "Settings",
    ...gemmy,
    el("h4", {}, "This phone"),
    field("Your name", me),
    ...(kern.token ? alertSwitch("Timer and reminder alerts") : []),
    field("Household key", key),
    el("h4", {}, "Look"),
    field("Light or dark", theme),
    field("Text size", size),
    field("Open to", openTo),
    el("h4", {}, "List"),
    toggle("Keep screen on", "keepAwake"),
    toggle("Show who added things", "showWho"),
    toggle("Suggest low things to grab", "showPickups"),
    toggle("Remind me what's usually due", "showDue"),
    el("h4", {}, "Pantry"),
    field("Group by", group),
    toggle("Show the aisle when you search", "showAisle"),
    el("h4", {}, "Household"),
    el("p", { className: "count" }, "Shared with the other phone"),
    el(
      "ul",
      { className: "choices" },
      opener("Stores", shownCount === state.lists.length ? String(state.lists.length) : `${shownCount} of ${state.lists.length}`, () => openStores(again)),
      opener("Aisles", String(state.aisles.length), () => openAisles(again)),
      opener("Categories", String(state.categories.length), () => openCategories(again)),
    ),
    ...krogerPart,
    el("h4", {}, "Data"),
    syncLine,
    syncNow,
    download,
    reset,
    ...(waiting ? [el("p", { className: "count" }, "Reload waits until changes are sent.")] : []),
    button("link back", () => {
      state.settings = { ...DEFAULTS, hiddenStores: state.settings.hiddenStores };
      setSetting("theme", "system");
      again();
    }, "Reset this phone's settings"),
    el("p", { className: "count about" }, `Version ${BUILD}`),
  );
}

declare const BUILD_ID: string;
const BUILD = typeof BUILD_ID === "string" ? BUILD_ID : "dev";

export function openStapleSheet(staple: Staple): void {
  open(
    staple.name,
    ...itemFields(
      { ...staple, itemId: staple.id, staple: staple.staple ?? true, usualListIds: usualStores(staple), usualQuantity: staple.usualQuantity ?? 1 },
      () => openStapleSheet(staple),
    ),
    ...(state.list && !Object.values(state.entries).flat().some((e) => !e.checked && e.itemId === staple.id) ? [closing("Add to the list", () => void addTo(staple.usualListId && state.lists.some((l) => l.id === staple.usualListId) ? staple.usualListId : state.list!, staple.name))] : []),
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
      return void open("Before you go", el("p", { className: "review" }, said));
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
  body.push(el("p", { className: "review" }, line || "Not enough trips yet."));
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

  // Receipt lines nobody has matched yet (the server says; nothing shows when none wait).
  const receipts = el("div");
  body.push(scanSection(openKitchen), receipts);

  body.push(button("link back", openSettings, "Settings"));
  open("History and sets", ...body);
  void receiptsWaiting().then((n) => {
    if (n > 0) receipts.append(button("wide", () => void openReceipts(openKitchen), `Receipts to check (${n})`));
  });
}

/** First run: what this phone is called, so the other person sees who added what. */
export function askWho(): void {
  setMe(""); // asked once; Done without a name is a skip
  const name = el("input", { type: "text", maxLength: 30, placeholder: "Your name", enterKeyHint: "done", autocapitalize: "words" });
  const done = (): void => {
    setMe(name.value);
    close();
  };
  const form = el("form", {}, boxed("Name", name), button("wide accent", done, "Save"));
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
  const form = el("form", {}, boxed("Name", name), button("wide accent", done, "Save"));
  form.onsubmit = (event) => (event.preventDefault(), done());
  open("Save as a set", el("p", { className: "review" }, items.join(", ")), form);
  name.focus();
}
