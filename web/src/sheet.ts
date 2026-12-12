// The bottom sheet behind the "more" button on a row: details of a list line
// and of the item itself.
import { boughtStaple, editEntry, editItem, removeEntry } from "./actions";
import { isTemp, state } from "./state";
import type { Entry, Staple } from "./types";

type Child = Node | string;

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...kids: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...kids);
  return node;
}

const dialog = el("dialog", { id: "sheet" });
document.body.append(dialog);
dialog.addEventListener("click", (event) => {
  if (event.target === dialog) dialog.close(); // tap outside
});

function field(label: string, control: HTMLElement): HTMLLabelElement {
  return el("label", { className: "field" }, el("span", {}, label), control);
}

function select(options: [value: string, label: string][], value: string, onPick: (value: string) => void): HTMLSelectElement {
  const node = el("select", {}, ...options.map(([v, label]) => el("option", { value: v, selected: v === value }, label)));
  node.onchange = () => onPick(node.value);
  return node;
}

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
  const patch = (change: Parameters<typeof editItem>[2]): void => editItem(item.itemId, item, change);

  const name = el("input", { type: "text", value: item.name, maxLength: 120, enterKeyHint: "done" });
  name.onchange = () => {
    const next = name.value.trim().replace(/\s+/g, " ");
    if (next && next !== item.name) {
      patch({ name: next });
      item.name = next;
      const title = dialog.querySelector("h3");
      if (title) title.textContent = next;
    } else name.value = item.name;
  };

  const aisleId = state.aisles.find((a) => a.name === item.aisle)?.id ?? "";
  const aisle = select(
    state.aisles.map((a): [string, string] => [a.id, a.name]),
    aisleId,
    (id) => patch({ aisleId: id }),
  );

  const store = select(
    [["", "Wherever I add it"], ...state.lists.map((l): [string, string] => [l.id, l.name])],
    item.usualListId ?? "",
    (id) => patch({ usualListId: id || null }),
  );

  const keep = el("input", { type: "checkbox", checked: item.staple });
  keep.onchange = () => patch({ staple: keep.checked });

  return [
    field("Name", name),
    field("Aisle", aisle),
    field("Usually from", store),
    el("label", { className: "field check" }, el("span", {}, "Keep in Pantry"), keep),
  ];
}

function open(title: string, ...body: Node[]): void {
  const done = el("button", { type: "button", className: "done" }, "Done");
  done.onclick = () => dialog.close();
  dialog.replaceChildren(el("div", { className: "sheethead" }, el("h3", {}, title), done), ...body);
  if (!dialog.open) dialog.showModal();
}

export function openEntrySheet(entry: Entry): void {
  const count = el("output", {}, String(entry.quantity));
  const step = (by: number): void => {
    const next = Math.min(99, Math.max(1, entry.quantity + by));
    if (next === entry.quantity) return;
    editEntry(entry, { quantity: next });
    count.textContent = String(next);
  };
  const less = el("button", { type: "button", ariaLabel: "One fewer" }, "−");
  const more = el("button", { type: "button", ariaLabel: "One more" }, "+");
  less.onclick = () => step(-1);
  more.onclick = () => step(1);

  const note = el("input", { type: "text", value: entry.note ?? "", maxLength: 80, placeholder: "Brand, size, anything", enterKeyHint: "done" });
  note.onchange = () => editEntry(entry, { note: note.value.trim() });

  const here = Object.entries(state.entries).find(([, entries]) => entries.includes(entry))?.[0];
  const moves = state.lists
    .filter((l) => l.id !== here)
    .map((l) => {
      const b = el("button", { type: "button", className: "wide" }, "Move to " + l.name);
      b.onclick = () => {
        editEntry(entry, { listId: l.id });
        dialog.close();
      };
      return b;
    });

  const remove = el("button", { type: "button", className: "wide danger" }, "Remove from list");
  remove.onclick = () => {
    removeEntry(entry);
    dialog.close();
  };

  const item =
    entry.itemId && !isTemp(entry.id)
      ? itemFields({
          itemId: entry.itemId,
          name: entry.name,
          aisle: entry.aisle,
          aislePos: entry.aislePos,
          staple: entry.staple ?? false,
          usualListId: entry.usualListId ?? null,
        })
      : [el("p", { className: "hint" }, "More options once this has synced.")];

  open(
    entry.name,
    el("div", { className: "field" }, el("span", {}, "How many"), el("div", { className: "stepper" }, less, count, more)),
    field("Note", note),
    ...moves,
    remove,
    el("h4", {}, "About this item"),
    ...item,
  );
}

export function openStapleSheet(staple: Staple): void {
  const bought = el("button", { type: "button", className: "wide" }, "Bought it");
  bought.onclick = () => {
    boughtStaple(staple);
    dialog.close();
  };
  open(
    staple.name,
    bought,
    ...itemFields({
      itemId: staple.id,
      name: staple.name,
      aisle: staple.aisle,
      aislePos: staple.aislePos,
      staple: true,
      usualListId: staple.usualListId ?? null,
    }),
  );
}
