// The bottom sheet behind the "more" button on a row: one list line and the item itself.
import { boughtStaple, editEntry, editItem, removeEntry } from "./actions";
import { button, el } from "./dom";
import { isTemp, state } from "./state";
import type { Entry, ItemPatch, Staple } from "./types";

const dialog = el("dialog", { id: "sheet" });
document.body.append(dialog);
dialog.onclick = (event) => {
  if (event.target === dialog) close(); // tap outside
};
dialog.oncancel = (event) => (event.preventDefault(), close()); // Escape

/** Slide away, then close. */
function close(): void {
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
}

/** Controls for the item itself; shared by list lines and pantry rows. */
function itemFields(item: ItemFacts): HTMLElement[] {
  const patch = (change: ItemPatch): void => editItem(item.itemId, item, change);

  const name = el("input", { type: "text", value: item.name, maxLength: 120, enterKeyHint: "done" });
  name.onchange = () => {
    const next = name.value.trim().replace(/\s+/g, " ");
    if (!next || next === item.name) return void (name.value = item.name);
    patch({ name: next });
    item.name = next;
    dialog.querySelector("h3")!.textContent = next;
  };
  const aisle = select(
    state.aisles.map((a) => [a.id, a.name]),
    state.aisles.find((a) => a.name === item.aisle)?.id ?? "",
    (aisleId) => patch({ aisleId }),
  );
  const store = select(
    [["", "Whichever list I'm on"], ...state.lists.map((l): [string, string] => [l.id, l.name])],
    item.usualListId ?? "",
    (id) => patch({ usualListId: id || null }),
  );
  const keep = el("input", { type: "checkbox", checked: item.staple, role: "switch" });
  keep.onchange = () => patch({ staple: keep.checked });

  return [field("Name", name), field("Aisle", aisle), field("Usually from", store), field("Keep in Pantry", keep)];
}

function open(title: string, ...body: Node[]): void {
  const headRow = draggable(el("div", { className: "sheethead" }, el("h3", {}, title), button("link", close, "Done")));
  dialog.replaceChildren(headRow, ...body);
  if (!dialog.open) dialog.showModal();
}

export function openEntrySheet(entry: Entry): void {
  const count = el("output", {}, String(entry.quantity));
  const step = (by: number) => () => {
    const next = Math.min(99, Math.max(1, entry.quantity + by));
    if (next !== entry.quantity) editEntry(entry, { quantity: next });
    count.textContent = String(next);
  };
  const stepper = el("div", { className: "stepper" }, button("", step(-1), "−", "One fewer"), count, button("", step(1), "+", "One more"));

  const note = el("input", { type: "text", value: entry.note ?? "", maxLength: 80, placeholder: "Brand, size", enterKeyHint: "done" });
  note.onchange = () => editEntry(entry, { note: note.value.trim() });

  const here = Object.keys(state.entries).find((id) => state.entries[id]?.includes(entry));
  const moves = state.lists.filter((l) => l.id !== here).map((l) => closing("Move to " + l.name, () => editEntry(entry, { listId: l.id })));

  const item =
    entry.itemId && !isTemp(entry.id)
      ? itemFields({ ...entry, itemId: entry.itemId, staple: entry.staple ?? false, usualListId: entry.usualListId ?? null })
      : [el("p", { className: "lead" }, "More options once this has synced.")];

  open(
    entry.name,
    el("div", { className: "field" }, el("span", {}, "How many"), stepper),
    field("Note", note),
    ...item,
    ...moves,
    closing("Remove from list", () => removeEntry(entry), "danger"),
  );
}

export function openStapleSheet(staple: Staple): void {
  open(
    staple.name,
    ...itemFields({ ...staple, itemId: staple.id, staple: true, usualListId: staple.usualListId ?? null }),
    closing("Bought it", () => boughtStaple(staple)),
  );
}
