// Draws the places from the saved state: Home (board.ts), Kitchen (List, Tonight, Pantry), Gemmy (chat.ts).
import { lineNow,
  addItem, addSet, cartHere, find, keepInPantry, sortPantry, parseQuantity, bought, clearCart, haveTheRest, moveEntry, pickUp, removeEntry,
  setStock, show, showOnly, tapStaple, toggle,
} from "./actions";
import { chatView, openEarlier } from "./chat";
import { holding, homeView } from "./board";
import { arrive, askGemmy, drawComposer, wireComposer } from "./composer";
import { button, el, icon, toTop } from "./dom";
import { exact, score } from "./find";
import { dueHere, keepsRunningOut, listed } from "./insight";
import { house } from "./house";
import { kern } from "./kern";
import { openGemmy } from "./me";
import { closePanel, onPanel, panel, panels } from "./panel";
import { cartLead, isKrogerList, krogerNotes } from "./kroger";
import { busy, holdable, moreButton, openMenu, type MenuAction } from "./menu";
import { askSetName, openAisles, openCategories, openEntrySheet, openKitchen, openReview, openSettings, openStapleSheet } from "./sheet";
import { currentEntries, isTemp, other, shownLists, state } from "./state";
import { alsoHere, homeOf, sellsAt } from "./stores";
import { closeTalk, onTalk, talk } from "./talk";
import { remindersLook } from "./reminders";
import { timers } from "./timers";
import { tonightView } from "./tonight";
import type { Entry, PantrySort, Staple, StockState, View } from "./types";
import { krogerWalk } from "./walk";

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;
const head = $("head");
const view = $("view");
const status = $("status");
const notice = $("notice");
const form = $<HTMLFormElement>("add");
const input = $<HTMLInputElement>("item");
const kitchen = $("kitchen");
kitchen.append(icon("list")); // a receipt: a clock would say timers
kitchen.onclick = openKitchen;
const settingsButton = $("settings");
settingsButton.append(icon("settings"));
settingsButton.onclick = openSettings;
const suggestBox = $("suggest");
const finder = $<HTMLFormElement>("find");
const query = $<HTMLInputElement>("q");
const clearQuery = $("clear");
const aisleBar = $("aisles");
// Gemmy's header is words, not icons.
const back = $("back");
const fresh = $("fresh");
const tabRow = $("tabs");
const answer = $("answer");
const answerBody = $("answerbody");
const stage = $("stage");
const whole = $("chat");
whole.onclick = $("answerchat").onclick = () => (closePanel(), show("kern"));
$("answerclose").onclick = closeTalk;
onTalk(() => render());
const words = [$("earlier"), $("gemmyset")] as const;
words[0].onclick = openEarlier;
words[1].onclick = openGemmy;
back.append(icon("back"));
back.onclick = () => panel()?.goBack();
fresh.onclick = () => panel()?.action?.act();
onPanel(() => render());
const still = matchMedia("(prefers-reduced-motion: reduce)");
const EASE = "cubic-bezier(.23, 1, .32, 1)";
const SPRING = "linear(0,.058,.18,.321,.455,.573,.671,.75,.812,.86,.897,.924,.945,.96,.971,.979,.985,.989,.992,.994,1)";

interface Row {
  /** Identifies the row across redraws so it can glide to its new spot. */
  key: string;
  title: string;
  sub?: string;
  trail?: string;
  cls?: string;
  lead?: Node;
  /** What a tap on the row does. */
  tap?: () => void;
  label?: string;
  /** A text button at the end of the row. */
  action?: Node;
  /** Drawn at the end of the row's body (after the trail). */
  end?: Node;
  /** Behind the row's ··· button. */
  more?: () => MenuAction[];
  /** Long press. */
  details?: () => void;
}

export function row(r: Row): HTMLLIElement {
  const text = el("span", { className: "text" }, el("span", {}, r.title), ...(r.sub ? [el("small", {}, r.sub)] : []));
  const trail = r.trail ? [el("span", { className: "trail" }, r.trail)] : [];
  const body = el(r.tap ? "button" : "div", { className: "body" }, ...(r.lead ? [r.lead] : []), text, ...trail, ...(r.end ? [r.end] : []));
  if (r.tap) body.onclick = r.tap;
  if (r.label) body.ariaLabel = r.label;
  const li = el("li", { className: r.cls ?? "" }, body);
  li.dataset.key = r.key;
  if (r.action) li.append(r.action);
  if (r.more) li.append(moreButton(r.title, r.more));
  if (r.details) holdable(body, r.details);
  return li;
}

/** A heading like a receipt's: name, a dashed rule, then how many (or an action). */
export function section(title: string, rows: Node[], action?: Node, cls = ""): Node[] {
  const end = action ?? el("span", { className: "n" }, String(rows.length));
  const h2 = el("h2", { className: cls }, el("span", {}, title), el("i", { className: "rule" }), end);
  h2.dataset.jump = title;
  return [h2, el("ul", { className: cls }, ...rows)];
}

/** A to Z, under a letter each, so nobody has to remember which aisle a thing was put in. */
function byLetter<T extends { name: string }>(rows: T[], draw: (row: T) => Node): Node[] {
  const sorted = [...rows].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  const groups = new Map<string, Node[]>();
  for (const r of sorted) {
    const first = r.name.normalize("NFD").charAt(0).toUpperCase();
    const letter = /[A-Z]/.test(first) ? first : "#";
    groups.set(letter, [...(groups.get(letter) ?? []), draw(r)]);
  }
  return [...groups].flatMap(([letter, drawn]) => section(letter, drawn, undefined, "letter"));
}

function byAisle<T extends { aisle: string; aislePos: number; name: string }>(rows: T[], draw: (row: T) => Node): Node[] {
  const sorted = [...rows].sort((a, b) => a.aislePos - b.aislePos || a.name.localeCompare(b.name));
  const groups = new Map<string, Node[]>();
  for (const r of sorted) groups.set(r.aisle, [...(groups.get(r.aisle) ?? []), draw(r)]);
  return [...groups].flatMap(([aisle, drawn]) => section(aisle, drawn));
}

/** The Kroger store's list: the household's aisle headings in Kroger's walking order (see walk.ts). */
function byKroger(rows: Entry[], draw: (row: Entry) => Node): Node[] {
  return krogerWalk(rows, state.kroger.items).flatMap((g) => section(g.aisle, g.entries.map(draw)));
}

/** By what kind of thing it is, whatever store it comes from; A to Z inside each. */
function byCategory(rows: Staple[], draw: (row: Staple) => Node): Node[] {
  const sorted = [...rows].sort(
    (a, b) => (a.categoryPos ?? 999) - (b.categoryPos ?? 999) || a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
  );
  const groups = new Map<string, Node[]>();
  for (const r of sorted) groups.set(r.category ?? "Other", [...(groups.get(r.category ?? "Other") ?? []), draw(r)]);
  return [...groups].flatMap(([category, drawn]) => section(category, drawn));
}

export const empty = (words: string): HTMLElement => el("p", { className: "empty" }, words);

// A checked row stays where it is while more are being tapped, then they all move together.
let quietUntil = 0;
let later = 0;

/** Tick the row now; the list catches up once the tapping stops. */
function tick(li: HTMLLIElement, on: boolean): void {
  quietUntil = Date.now() + 600;
  li.classList.toggle("done", on);
  li.querySelector(".body")?.setAttribute("aria-pressed", String(on));
}

/** Small print under a line: the note, the store's list it's really on (a line shown here
 *  from another store), the other store it's also on, who added or ticked it. */
function entryNotes(entry: Entry): string {
  const here = state.list;
  const home = homeOf(state.entries, entry);
  const away = home && home !== here ? state.lists.find((l) => l.id === home) : undefined;
  const twin = entry.checked || away
    ? undefined
    : state.lists.find((l) => l.id !== here && (state.entries[l.id] ?? []).some((e) => !e.checked && e.itemId && e.itemId === entry.itemId));
  const by = entry.checked ? other(entry.checkedBy) : other(entry.addedBy);
  const kroger = entry.checked ? [] : krogerNotes(entry);
  return [entry.note, ...kroger, away && "On " + away.name, twin && "Also on " + twin.name, by].filter(Boolean).join(" · ");
}

/** Added by the other person since this list was last looked at. */
const isNew = (entry: Entry): boolean =>
  !entry.checked && !!other(entry.addedBy) && Date.parse(entry.addedAt ?? "") > (state.seenAt[state.list ?? ""] ?? Infinity);

function entryRow(entry: Entry): HTMLLIElement {
  const now = (): Entry => lineNow(entry);
  const li: HTMLLIElement = row({
    key: entry.name.toLowerCase(),
    title: entry.name,
    sub: entryNotes(entry),
    trail: entry.quantity > 1 ? String(entry.quantity) : "",
    cls: (entry.checked ? "done " : "") + (isTemp(entry.id) ? "pending " : "") + (isNew(entry) ? "new" : ""),
    lead: el("span", { className: "box" }),
    tap: () => {
      toggle(now());
      tick(li, now().checked);
    },
    more: () => [
      { label: "Edit", act: () => openEntrySheet(now()) },
      ...(entry.checked ? [] : shownLists().filter((l) => l.id !== homeOf(state.entries, now())).map((l) => ({ label: "Move to " + l.name, act: () => moveEntry(entry, l.id) }))),
      { label: "Remove", act: () => removeEntry(entry), cls: "danger" },
    ],
    details: () => openEntrySheet(now()),
  });
  li.querySelector(".body")?.setAttribute("aria-pressed", String(entry.checked));
  if (isNew(entry)) li.querySelector(".text > span")?.append(el("span", { className: "sr" }, ", new"));
  return li;
}

const WORD: Record<StockState, string> = { UNKNOWN: "", STOCKED: "Have", LOW: "Low", OUT: "Out" };

/** A hint under a Pantry row, from its history: due, or keeps running out. */
interface Hint {
  sub: string;
}

function stapleRow(staple: Staple, hint?: Hint, where = false): HTMLLIElement {
  const word = WORD[staple.state];
  const low = staple.state === "LOW";
  return row({
    key: staple.id,
    title: staple.name,
    sub: [where && staple.aisle, hint?.sub].filter(Boolean).join(" · "),
    trail: staple.state === "STOCKED" ? "" : word, // "Have" on every row is noise; Low and Out stand out
    cls: staple.state.toLowerCase() + (hint ? " hinted" : ""),
    tap: () => tapStaple(staple),
    label: [staple.name, word.toLowerCase(), where && staple.aisle, hint?.sub.toLowerCase()].filter(Boolean).join(", ") + ". Tap for " + (staple.state === "OUT" ? "have" : "out"),
    more: () => [
      { label: "Edit", act: () => openStapleSheet(staple) },
      staple.state === "OUT" ? { label: "We have it", act: () => setStock(staple, "STOCKED") } : { label: "We're out", act: () => setStock(staple, "OUT") },
      { label: low ? "Not low" : "Running low", act: () => setStock(staple, low ? "STOCKED" : "LOW") },
      { label: "Just bought it", act: () => bought(staple.id) },
    ],
    details: () => openStapleSheet(staple),
  });
}

/** Pantry hints, only where there's history behind them; at most three "probably due". */
function pantryHints(): Map<string, Hint> {
  const hints = new Map<string, Hint>();
  for (const s of state.stats.filter(keepsRunningOut)) hints.set(s.id, { sub: "Keeps running out" });
  const waiting = listed();
  const due = state.stats.filter((s) => s.due && !waiting.has(s.id) && !hints.has(s.id));
  due.sort((a, b) => (b.daysSinceBought ?? 0) / (b.usualGap ?? 1) - (a.daysSinceBought ?? 0) / (a.usualGap ?? 1));
  for (const s of due.slice(0, 3)) hints.set(s.id, { sub: "Probably due" });
  return hints;
}

/** Worth grabbing at this store: marked low, sold here (any store, or one of its stores), and not on a list. */
function pickups(): Staple[] {
  const waiting = listed();
  return state.pantry.filter((s) => s.state === "LOW" && sellsAt(s, state.list) && !waiting.has(s.id));
}

function pickupRow(staple: Staple): HTMLLIElement {
  const li: HTMLLIElement = row({
    key: staple.name.toLowerCase(),
    title: staple.name,
    sub: "Low",
    lead: el("span", { className: "box" }),
    tap: () => {
      tick(li, true);
      pickUp(staple.name);
    },
    label: staple.name + ", low. Tap when it's in the cart.",
    more: () => [
      { label: "Need it", act: () => addItem(staple.name) },
      { label: "Edit", act: () => openStapleSheet(staple) },
    ],
    details: () => openStapleSheet(staple),
  });
  return li;
}

/** A line of small mono text with a text button at the end. */
export const lead = (words: string, action?: Node, cls = ""): HTMLElement => el("p", { className: "lead " + cls }, words, ...(action ? [action] : []));

function listView(): Node[] {
  // This store's own lines, plus lines on other stores' lists that can be bought here too.
  const own = currentEntries();
  const open = [...own.filter((e) => !e.checked), ...(state.list ? alsoHere(state.entries, state.lists, state.list) : [])];
  const done = state.list ? cartHere(state.list) : [];
  const entries = [...open, ...done];
  const extra = state.settings.showPickups ? pickups() : [];
  const out: Node[] = [];
  for (const s of state.shopping.filter((s) => other(s.who))) {
    const mins = Math.round((Date.now() - Date.parse(s.since)) / 60_000);
    out.push(lead(`${s.who} is at ${s.list}` + (mins >= 2 ? ` · ${mins} min` : ""), undefined, "shopper"));
  }
  const due = state.settings.showDue ? dueHere(state.list) : [];
  if (due.length) out.push(lead(due.length === 1 ? "One usual thing due" : `${due.length} usual things due`, button("link", () => openReview(due), "Review")));
  if (done.length) {
    const meter = el("progress", { max: entries.length, value: done.length });
    out.push(el("p", { className: "progress" }, `${done.length} of ${entries.length} in the cart`, meter));
  }
  const cart = cartLead();
  if (cart) out.push(cart);
  out.push(...(isKrogerList(state.list) ? byKroger(open, entryRow) : byAisle(open, entryRow)));
  if (!open.length) out.push(empty(entries.length ? "That's everything." : "Nothing to buy."));
  if (extra.length) out.push(...section("If you're there", extra.map(pickupRow), undefined, "optional"));
  if (done.length) out.push(...section("In the cart", done.map(entryRow), button("link", clearCart, "Clear")));
  if (open.length >= 3) out.push(lead("", button("link", () => askSetName(open.map((e) => e.name)), "Save these as a set"), "foot"));
  return out;
}

function pantryView(): Node[] {
  const hints = pantryHints();
  if (state.find.trim()) return foundView(hints);
  if (!state.pantry.length) return [empty("Nothing in the Pantry yet.")];
  const sort = state.pantrySort;
  // A to Z and by category show each thing's aisle under it, so where it lives is learned by looking.
  const draw = (s: Staple): Node => stapleRow(s, hints.get(s.id), sort !== "aisle" && state.settings.showAisle);
  const group = (rows: Staple[]): Node[] => (sort === "az" ? byLetter(rows, draw) : sort === "category" ? byCategory(rows, draw) : byAisle(rows, draw));
  if (state.pantryOnly) return group(state.pantry.filter((s) => s.state === state.pantryOnly));
  const kept = state.pantry.filter((s) => s.staple !== false);
  const unmarked = kept.filter((s) => s.state === "UNKNOWN").length;
  const setup = unmarked ? [lead(`${unmarked} not marked yet`, button("link", haveTheRest, "We have them"))] : [];
  const editor = sort === "category" ? button("link", () => openCategories(), "Edit categories") : button("link", () => openAisles(), "Edit aisles");
  return [...setup, ...group(state.pantry), lead("", editor, "foot")];
}

/** What the find box turned up, best first, with each row's aisle; and a way to add what isn't there. */
function foundView(hints: Map<string, Hint>): Node[] {
  const typed = state.find.trim();
  const shown = state.pantryOnly ? state.pantry.filter((s) => s.state === state.pantryOnly) : state.pantry;
  const hits = shown
    .map((s) => ({ s, rank: score(typed, s.name, s.aisle) }))
    .filter((h): h is { s: Staple; rank: number } => h.rank !== undefined)
    .sort((a, b) => a.rank - b.rank || a.s.aislePos - b.s.aislePos || a.s.name.localeCompare(b.s.name));
  const out: Node[] = [];
  if (hits.length) out.push(el("ul", { className: "found" }, ...hits.map((h) => stapleRow(h.s, hints.get(h.s.id), state.settings.showAisle))));
  else if (state.pantryOnly) out.push(empty(`Nothing ${WORD[state.pantryOnly].toLowerCase()} matches.`));
  // Offer to add it when nothing matched, or when it's a known thing that just isn't kept yet.
  const known = state.names.find((n) => exact(typed, n));
  const offer = !state.pantryOnly && typed.length >= 2 && !state.pantry.some((s) => exact(typed, s.name)) && (!hits.length || known);
  if (offer) {
    const name = known ?? typed.charAt(0).toUpperCase() + typed.slice(1);
    out.push(
      el(
        "div",
        { className: "keep" },
        el("p", {}, hits.length ? `${name} isn't kept in the Pantry.` : `No ${name} in the Pantry.`),
        button("wide accent", () => keepInPantry(name), "Keep it in the Pantry"),
        button("wide", () => keepInPantry(name, true), "We're out of it"),
      ),
    );
  }
  return out;
}

const SORTS: [PantrySort, string, string][] = [
  ["az", "A–Z", "A to Z"],
  ["aisle", "Aisles", "By aisle"],
  ["category", "Categories", "By category"],
];

/** Across the top of the Pantry: how it's grouped (tap to choose), then letters, aisles or
 *  categories to jump to. The one on screen is underlined. */
function drawAisleBar(): void {
  const on = state.view === "pantry" && !state.find.trim() && state.lists.length > 0;
  const heads = on ? [...view.querySelectorAll<HTMLElement>("h2[data-jump]")] : [];
  aisleBar.hidden = !heads.length;
  if (aisleBar.hidden) return void aisleBar.replaceChildren();
  const az = state.pantrySort === "az";
  const [, short] = SORTS.find(([k]) => k === state.pantrySort) ?? SORTS[0]!;
  const sort: HTMLButtonElement = Object.assign(
    button("sort", () => openMenu(sort, SORTS.map(([k, , words]) => ({ label: words, on: k === state.pantrySort, act: () => sortPantry(k) })), "Group the Pantry"), short),
    { ariaLabel: `${short}. Change grouping`, ariaHasPopup: "menu" },
  );
  sort.append(el("span", { className: "caret", innerHTML: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 10l5 5 5-5"/></svg>' }));
  aisleBar.classList.toggle("letters", az);
  const jumps = el(
    "div",
    { className: "jumps" },
    ...heads.map((h2) => {
      const name = h2.dataset.jump ?? "";
      return Object.assign(button("", () => jumpTo(name), name), { ariaLabel: `Go to ${name}` });
    }),
  );
  aisleBar.replaceChildren(sort, jumps);
  spy();
}

const headerBottom = (): number => document.querySelector("header")!.getBoundingClientRect().bottom;

function jumpTo(aisle: string): void {
  const h2 = view.querySelector<HTMLElement>(`h2[data-jump="${CSS.escape(aisle)}"]`);
  if (!h2) return;
  const top = view.scrollTop + h2.getBoundingClientRect().top - headerBottom() + 1;
  view.scrollTo({ top, behavior: still.matches ? "auto" : "smooth" });
}

/** Underline the aisle at the top of the screen, and keep it in view in the bar. */
function spy(): void {
  if (aisleBar.hidden) return;
  const line = headerBottom() + 8;
  const heads = [...view.querySelectorAll<HTMLElement>("h2[data-jump]")];
  const atBottom = view.clientHeight + view.scrollTop >= view.scrollHeight - 2;
  const current = atBottom ? heads[heads.length - 1] : (heads.filter((h) => h.getBoundingClientRect().top <= line).pop() ?? heads[0]);
  const jumps = aisleBar.querySelector<HTMLElement>(".jumps");
  for (const b of aisleBar.querySelectorAll<HTMLElement>(".jumps button")) {
    const on = b.textContent === current?.dataset.jump;
    if (on === (b.ariaCurrent === "true")) continue;
    b.ariaCurrent = on ? "true" : null;
    if (on && jumps) jumps.scrollTo({ left: b.offsetLeft - jumps.offsetLeft - 12, behavior: still.matches ? "auto" : "smooth" });
  }
}
view.addEventListener("scroll", () => {
  spy();
  document.body.classList.toggle("scrolled", (state.view !== "kern" || !!panel()) && view.scrollTop > 4);
}, { passive: true });

/** The screen's title, as text tabs when there is more than one thing to show. */
function tabs(label: string, items: { name: string; count?: number; on: boolean; pick: () => void }[]): Node {
  const drawn = items.map((t) => {
    const tab = Object.assign(button("", t.pick, t.name), { role: "tab", ariaSelected: String(t.on) });
    if (t.count) tab.append(el("span", { className: "n" }, String(t.count)));
    return tab;
  });
  return el("div", { role: "tablist", ariaLabel: label }, ...drawn);
}

function title(): Node {
  if (state.view === "home") return el("h1", {}, "Home");
  if (state.view === "kern") return el("h1", {}, panel()?.title ?? "Gemmy");
  return el("div", {}, el("h1", { className: "sr" }, PLACE[state.view]), el(
    "div",
    { className: "rooms", role: "group", ariaLabel: "Kitchen" },
    ...ROOMS.map((v) => Object.assign(button("", () => show(v), PLACE[v]), { ariaPressed: String(v === state.view) })),
  ));
}

/** The row under the title: which store, or what's low and out. */
function tabsView(): Node[] {
  if (!state.lists.length || state.locked || (state.view !== "list" && state.view !== "pantry")) return [];
  if (state.view === "list") {
    const open = (id: string): number => (state.entries[id] ?? []).filter((e) => !e.checked).length + alsoHere(state.entries, state.lists, id).length;
    if (shownLists().length < 2) return [];
    return [tabs("Stores", shownLists().map((l) => ({ name: l.name, count: open(l.id), on: l.id === state.list, pick: () => show("list", l.id) })))];
  }
  const count = (s: StockState): number => state.pantry.filter((p) => p.state === s).length;
  const filters = (["LOW", "OUT"] as const).filter((s) => count(s));
  if (!filters.length) return [];
  return [tabs("Pantry", [
    { name: "Everything", on: !state.pantryOnly, pick: () => showOnly(null) },
    ...filters.map((s) => ({ name: WORD[s], count: count(s), on: state.pantryOnly === s, pick: () => showOnly(s) })),
  ])];
}

const VIEWS: Record<View, () => Node[]> = { home: homeView, list: listView, pantry: pantryView, tonight: tonightView, kern: chatView };
/** What each place is called. The assistant's place keeps its old internal name in the code. */
const PLACE: Record<View, string> = { home: "Home", list: "List", pantry: "Pantry", tonight: "Tonight", kern: "Gemmy" };
/** The rooms of Kitchen; its button opens the one last used. */
const ROOMS: View[] = ["list", "tonight", "pantry"];
let room: View = ROOMS.includes(state.view) ? state.view : "list";
const inKitchen = (): boolean => ROOMS.includes(state.view);
/** In the middle of the bottom bar: a window to ask Gemmy, from anywhere. */
const plus = button("plus", () => (kern.token && !kern.refused ? askGemmy() : show("kern")), icon("plus"), "Ask Gemmy");
plus.append("Ask");
const places = (["Home", "Kitchen"] as const).map((name) => {
  const place = button("", () => (closePanel(), show(name === "Home" ? "home" : room)), icon(name === "Home" ? "home" : "tonight"));
  place.append(name);
  $("places").append(place, ...(name === "Home" ? [plus] : []));
  return [name, place] as const;
});

/** Rows waiting for the first load: the shape of a list, gently pulsing. */
const skeleton = (): Node[] =>
  [44, 62, 38, 54, 70, 46].map((width) => {
    const bar = el("i");
    bar.style.width = width + "%";
    return el("div", { className: "skel" }, el("i"), bar);
  });

/** A redraw swaps rows and tabs for new ones. Whoever was on one with a keyboard or VoiceOver stays on it. */
function holdFocus(): () => void {
  const was = document.activeElement;
  const host = was && [view, head, tabRow].find((h) => h.contains(was));
  if (!was || !host) return () => {};
  const key = was.closest<HTMLElement>("li[data-key]")?.dataset.key;
  if (host === view && !key) return () => {};
  const at = [...(key ? was.closest("li")! : host).querySelectorAll("button")].indexOf(was as HTMLButtonElement);
  return () => {
    if (was.isConnected) return;
    const place = key ? view.querySelector(`li[data-key="${CSS.escape(key)}"]`) : host;
    place?.querySelectorAll("button")[at]?.focus({ preventScroll: true });
  };
}

function draw(): void {
  if (state.pantryOnly && !state.pantry.some((s) => s.state === state.pantryOnly)) state.pantryOnly = null;
  if (inKitchen()) room = state.view;
  document.body.dataset.view = state.view;
  const refocus = holdFocus();
  head.replaceChildren(title());
  tabRow.replaceChildren(...tabsView());
  form.hidden = state.view !== "list" || !state.list;
  if (form.hidden) suggestBox.replaceChildren();
  finder.hidden = state.view !== "pantry" || !state.lists.length;
  if (query.value !== state.find) query.value = state.find;
  clearQuery.hidden = !state.find;
  const talking = state.view === "kern" && !!kern.origin && !!kern.token;
  const sub = state.view === "kern" ? panel() : null;
  settingsButton.hidden = talking || !!sub; // Gemmy's header has words instead
  kitchen.hidden = !inKitchen();
  whole.hidden = state.view !== "home" || !kern.origin || !kern.token;
  for (const b of words) b.hidden = !talking || !!sub;
  plus.hidden = !kern.origin;
  back.hidden = !sub;
  back.ariaLabel = sub?.back ?? "Back";
  fresh.hidden = !sub?.action;
  fresh.textContent = sub?.action?.label ?? "";
  const loading = state.locked ? [empty("This phone needs the household key."), button("wide accent", openSettings, "Enter it in Settings")]
    : state.online ? skeleton() : [empty("Offline. Open this once at home first.")];
  // Gemmy has its own pairing, so it works without the household key too.
  const nodes = sub ? [sub.body] : state.view === "kern" || state.view === "home" || (state.lists.length && !state.locked) ? VIEWS[state.view]() : loading;
  // The chat is one node that updates itself: putting it back would lose its scrolling and the keyboard.
  if (nodes.length !== 1 || view.firstChild !== nodes[0] || view.childNodes.length !== 1) view.replaceChildren(...nodes);
  refocus();
  drawAnswer();
  drawComposer();
  drawAisleBar();
  for (const [name, place] of places) place.ariaCurrent = (name === "Home" ? state.view === "home" : inKitchen()) ? "page" : null;
  const waiting = state.queue.length;
  status.textContent = state.locked ? "Needs the key" : !state.online ? (waiting ? `Offline · ${waiting} to send` : "Offline") : waiting ? "Saving" : "";
  status.className = state.online && !state.locked ? "late" : ""; // "Saving" only shows if it takes a while
  placeNotice();
  notice.hidden = !state.notice;
  if (state.notice) {
    const acts = [
      ...(state.notice.undo ? [button("link", state.notice.undo, state.notice.label ?? "Undo")] : []),
      ...(state.notice.more ? [button("link", state.notice.more.act, state.notice.more.label)] : []),
    ];
    notice.replaceChildren(state.notice.text, ...(acts.length > 1 ? [el("span", { className: "acts" }, ...acts)] : acts));
  }
  badge();
}

/** Gemmy's answer, over whatever place this is. The conversation is one node: it's here or in its own place, never both. */
function drawAnswer(): void {
  const on = talk.open && state.view !== "kern" && !!kern.token && !kern.refused;
  document.body.classList.toggle("answering", on);
  document.body.classList.toggle("kern-place", state.view === "kern" && !!kern.token);
  // Nothing behind the answer can be reached while it's up.
  for (const part of [document.querySelector("header")!, view, $("places")]) part.inert = on;
  if (!on) {
    const closing = !answer.hidden && answer.contains(document.activeElement);
    answer.hidden = true;
    if (closing) plus.focus({ preventScroll: true });
    return void answerBody.replaceChildren();
  }
  const nodes = talk.fresh ? [] : chatView();
  if (answerBody.firstChild !== (nodes[0] ?? null)) answerBody.replaceChildren(...nodes);
  const opening = answer.hidden;
  answer.hidden = false;
  if (!opening) return;
  arrive();
  if (!still.matches) answer.animate([{ transform: "translateY(100%)" }, {}], { duration: 490, easing: SPRING });
}
// A tap on the dimmed page puts the answer away, and does nothing else.
addEventListener("click", (event) => {
  if (answer.hidden || (event.target as Element).closest("#answer, #ask, #notice, dialog, .menu")) return;
  event.preventDefault();
  event.stopPropagation();
  closeTalk();
}, true);
addEventListener("keydown", (event) => event.key === "Escape" && talk.open && !busy() && !document.querySelector("dialog[open]") && closeTalk());

/** An open sheet makes the page behind it untouchable, so the notice (and its Undo) goes inside it. */
function placeNotice(): void {
  const host = document.querySelector("dialog[open]:not(.closing)") ?? stage;
  if (notice.parentElement !== host) host.append(notice);
}
const sheet = document.getElementById("sheet");
if (sheet) new MutationObserver(placeNotice).observe(sheet, { attributes: true, attributeFilter: ["open", "class"] });

/** The app icon shows how many things are left to buy. */
function badge(): void {
  const open = Object.values(state.entries).flat().filter((e) => !e.checked).length;
  const nav = navigator as Navigator & { setAppBadge?: (n: number) => Promise<void>; clearAppBadge?: () => Promise<void> };
  void (open ? nav.setAppBadge?.(open) : nav.clearAppBadge?.())?.catch(() => {});
}

/** Redraw, then glide rows that moved and fade in rows that are new. */
function glide(): void {
  const rows = (): HTMLElement[] => [...view.querySelectorAll<HTMLElement>("li[data-key]")];
  for (const li of rows()) for (const running of li.getAnimations()) running.cancel(); // measure where rows really are
  const before = new Map(rows().map((li) => [li.dataset.key, li.getBoundingClientRect().top]));
  draw();
  if (still.matches || !before.size) return;
  for (const li of rows()) {
    const was = before.get(li.dataset.key);
    const moved = was === undefined ? 0 : was - li.getBoundingClientRect().top;
    if (was === undefined) li.animate([{ opacity: 0, transform: "translateY(-8px)" }, {}], { duration: 180, easing: EASE });
    else if (Math.abs(moved) > 1) li.animate([{ transform: `translateY(${moved}px)` }, {}], { duration: 240, easing: EASE });
  }
}

let drawn = "";
let scope = "";
let foundFor = "";

export function render(): void {
  clearTimeout(later);
  const wait = busy() || holding() ? 300 : quietUntil - Date.now();
  if (wait > 0) {
    later = window.setTimeout(render, wait);
    return;
  }
  const { view: place, list, pantryOnly, lists, entries, pantry, stats, rhythm, sets, shopping, me, snoozed, settings, online, queue, notice: note } = state;
  const next = JSON.stringify([place, list, pantryOnly, lists, entries, pantry, stats, rhythm, sets, shopping, me, snoozed, settings, online, queue.length, note?.text, state.find, state.pantrySort, state.tonight, state.locked, state.tickedAt, state.kroger, kern.rev, panels.rev, house.rev, talk.rev, timers.rev, remindersLook()]);
  if (next === drawn) return; // nothing on screen would change
  drawn = next;
  const here = `${place} ${list} ${pantryOnly} ${lists.length} ${state.pantrySort} ${place === "kern" ? `${kern.open} ${panel()?.title ?? ""}` : ""}`;
  if (here === scope && state.find !== foundFor) {
    // Typing in the find box: show the matches at once, from the top, no motion.
    foundFor = state.find;
    draw();
    return toTop();
  }
  if (here === scope) return glide();
  foundFor = state.find;
  const wasChat = scope.startsWith("kern ");
  scope = here;
  draw();
  if (place === "kern") {
    if (panel()) view.scrollTop = 0;
    else arrive();
    if (wasChat) return; // the first words of a new chat aren't a change of place
  }
  if (!still.matches) view.animate([{ opacity: 0, transform: "translateY(6px)" }, {}], { duration: 180, easing: EASE });
}

/** One suggestion under the add box. */
function option(label: Node[], pick: () => void): HTMLLIElement {
  const node = Object.assign(el("button", { type: "button", className: "body" }, ...label), { onclick: pick });
  node.onpointerdown = (event) => event.preventDefault(); // keep the keyboard up
  return el("li", {}, node);
}

/** What the add box offers: catalog matches, or saved sets and what gets bought most while it is empty. */
function suggest(): void {
  const typed = input.value.trim();
  const { name, quantity } = parseQuantity(typed);
  const q = name.toLowerCase();
  const waiting = listed();
  if (!typed) {
    if (document.activeElement !== input) return void suggestBox.replaceChildren();
    const sets = state.sets.map((set) => option([el("span", {}, set.name), el("span", { className: "trail" }, String(set.items.length))], () => pickSet(set)));
    const often = state.stats.filter((s) => s.bought > 1 && !waiting.has(s.id)).slice(0, 5 - Math.min(sets.length, 3));
    return void suggestBox.replaceChildren(...sets.slice(0, 3), ...often.map((s) => option([el("span", {}, s.name)], () => add(s.name))));
  }
  const hits = q.length < 2 ? [] : state.names.filter((n) => n.toLowerCase().includes(q));
  hits.sort((a, b) => Number(b.toLowerCase().startsWith(q)) - Number(a.toLowerCase().startsWith(q)));
  const count = quantity ? [el("span", { className: "trail" }, String(quantity))] : [];
  suggestBox.replaceChildren(...hits.slice(0, 5).map((n) => option([el("span", {}, n), ...count], () => add((quantity ? quantity + " " : "") + n))));
}

function pickSet(set: (typeof state.sets)[number]): void {
  addSet(set);
  input.value = "";
  suggest();
}

function add(raw: string): void {
  addItem(raw);
  input.value = "";
  suggest();
}

function wireFind(): void {
  query.oninput = () => find(query.value);
  finder.onsubmit = (event) => {
    event.preventDefault();
    query.blur(); // the results are already showing; put the keyboard away
  };
  query.onkeydown = (event) => {
    if (event.key === "Escape") find("");
  };
  clearQuery.onpointerdown = (event) => event.preventDefault(); // keep the keyboard up
  clearQuery.onclick = () => {
    find("");
    query.focus();
  };
  // Scrolling the results puts the keyboard away, so all of them can be seen.
  view.addEventListener("touchmove", () => document.activeElement === query && query.blur(), { passive: true });
}

export function wireAddBox(): void {
  wireFind();
  wireComposer();
  form.onsubmit = (event) => {
    event.preventDefault();
    add(input.value);
  };
  input.oninput = input.onfocus = suggest;
  // Moving on to a suggestion with the keyboard isn't leaving.
  form.parentElement!.addEventListener("focusout", (event) => {
    const to = event.relatedTarget as Node | null;
    if (!to || (to !== input && !suggestBox.contains(to))) suggestBox.replaceChildren();
  });
}
