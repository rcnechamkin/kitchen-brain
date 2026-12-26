// Draws the places from the saved state: Home (board.ts), a store's list, Dinner (tonight.ts), the Pantry, Gemmy (chat.ts).
import { lineNow,
  addItem, addSet, cartHere, find, keepInPantry, sortPantry, parseQuantity, bought, clearCart, haveTheRest, pickUp,
  setStock, show, showOnly, toggle,
} from "./actions";
import { chatView, openEarlier } from "./chat";
import { homeView } from "./board";
import { arrive, askGemmy, drawComposer, talkGemmy, wireComposer } from "./composer";
import { button, el, icon, toTop } from "./dom";
import { exact, score } from "./find";
import { dueHere, keepsRunningOut, listed } from "./insight";
import { house } from "./house";
import { kern } from "./kern";
import { openGemmy } from "./me";
import { closePanel, onPanel, panel, panels } from "./panel";
import { cartLead, isKrogerList, krogerNotes } from "./kroger";
import { busy, holdable, openMenu } from "./menu";
import { micWorks } from "./mic";
import { askSetName, openAisles, openCategories, openEntrySheet, openKitchen, openReview, openSettings, openStapleSheet } from "./sheet";
import { currentEntries, isTemp, other, shownLists, state } from "./state";
import { bare, lowered, named, runs, worksNow } from "./signs";
import { alsoHere, homeOf, sellsAt } from "./stores";
import { closeTalk, onTalk, talk } from "./talk";
import { remindersLook } from "./reminders";
import { day } from "./day";
import { skyButton } from "./day-view";
import { timers } from "./timers";
import { tonightNow, tonightView } from "./tonight";
import type { Entry, PantrySort, Staple, StockState, View } from "./types";
import { aisleLabel, krogerWalk } from "./walk";
import { sameDay } from "./words";

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;
const head = $("head");
const view = $("view");
const status = $("status");
const notice = $("notice");
const form = $<HTMLFormElement>("add");
const input = $<HTMLInputElement>("item");
const edit = $("edit");
edit.onclick = () => ((fixing = !fixing), render());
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
$("answerchat").onclick = () => (closePanel(), show("kern"));
$("answerclose").onclick = closeTalk;
onTalk(() => render());
const words = [$("earlier"), $("gemmyset")] as const;
words[0].onclick = openEarlier;
words[1].onclick = openGemmy;
back.append(icon("back"));
back.onclick = () => (panel() ? panel()!.goBack() : show(place));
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
  /** Who put it here, beside the run of things they added together. */
  by?: Node;
  cls?: string;
  lead?: Node;
  /** What a tap on the row does. */
  tap?: () => void;
  label?: string;
  /** A text button at the end of the row. */
  action?: Node;
  /** Drawn at the end of the row's body (after the trail). */
  end?: Node;
  /** Long press. */
  details?: () => void;
}

export function row(r: Row): HTMLLIElement {
  const text = el("span", { className: "text" }, el("span", {}, r.title), ...(r.sub ? [el("small", {}, r.sub)] : []));
  const trail = r.trail ? [el("span", { className: "trail" }, r.trail)] : [];
  const body = el(r.tap ? "button" : "div", { className: "body" }, ...(r.lead ? [r.lead] : []), text, ...trail, ...(r.by ? [r.by] : []), ...(r.end ? [r.end] : []));
  if (r.tap) body.onclick = r.tap;
  if (r.label) body.ariaLabel = r.label;
  const li = el("li", { className: r.cls ?? "" }, body);
  li.dataset.key = r.key;
  if (r.action) li.append(r.action);
  if (r.details) holdable(body, r.details);
  return li;
}

/** A part of the store, or the Pantry: its sign down the side, its things beside it. "Aisle 7" is mostly the number. */
export function section(title: string, rows: Node[], number = ""): Node[] {
  const own = /^aisle\s+(\S+)$/i.exec(title)?.[1];
  const h2 = el("h2", { className: "tag" }, ...(own ? [el("small", {}, "Aisle"), " ", el("b", {}, own)] : [title, ...(number ? [el("small", {}, `Aisle ${number}`)] : [])]));
  h2.dataset.jump = title;
  return [el("section", { className: "aisle" }, h2, el("ul", {}, ...rows))];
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
  return [...groups].flatMap(([letter, drawn]) => section(letter, drawn));
}

function byAisle<T extends { aisle: string; aislePos: number; name: string }>(rows: T[], draw: (rows: T[]) => Node[]): Node[] {
  const sorted = [...rows].sort((a, b) => a.aislePos - b.aislePos || a.name.localeCompare(b.name));
  const groups = new Map<string, T[]>();
  for (const r of sorted) groups.set(r.aisle, [...(groups.get(r.aisle) ?? []), r]);
  return [...groups].flatMap(([aisle, mine]) => section(aisle, draw(mine)));
}

/** The Kroger store's list: the household's aisle headings in Kroger's walking order (see walk.ts). When everything under
 *  one is in the same aisle there, the sign says so once. */
function byKroger(rows: Entry[]): Node[] {
  return krogerWalk(rows, state.kroger.items).flatMap((g) => {
    const labels = new Set(g.entries.map((e) => (e.itemId ? aisleLabel(state.kroger.items[e.itemId]) : "")));
    const same = labels.size === 1 ? (/^Aisle (\d+)$/.exec([...labels][0]!)?.[1] ?? "") : "";
    return section(g.aisle, entryRows(g.entries, same && `Aisle ${same}`), same);
  });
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
 *  from another store's list), the other store it's also on. `said` is what the sign beside it says already. */
function entryNotes(entry: Entry, said = ""): string {
  const here = state.list;
  const home = homeOf(state.entries, entry);
  const away = home && home !== here ? state.lists.find((l) => l.id === home) : undefined;
  const twin = away ? undefined : state.lists.find((l) => l.id !== here && (state.entries[l.id] ?? []).some((e) => !e.checked && e.itemId && e.itemId === entry.itemId));
  const words = [entry.note, ...krogerNotes(entry).filter((n) => n !== said), away && "on the " + away.name + " list", twin && "also on " + twin.name].filter(Boolean).join(", ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Added by the other person since this list was last looked at. */
const isNew = (entry: Entry): boolean =>
  !entry.checked && !!other(entry.addedBy) && Date.parse(entry.addedAt ?? "") > (state.seenAt[state.list ?? ""] ?? Infinity);

/** Tapping a line changes it instead of ticking it. */
let fixing = false;

const addedAt = (at: number): string => (!at ? "" : sameDay(at, Date.now()) ? bare(at) : new Date(at).toLocaleDateString("en", { weekday: "short" }));

function entryRows(entries: Entry[], said = ""): Node[] {
  const who = runs(entries, (e) => other(e.addedBy));
  return entries.map((e, i) => entryRow(e, who[i]!, said));
}

function entryRow(entry: Entry, who: ReturnType<typeof runs>[number], said: string): HTMLLIElement {
  const now = (): Entry => lineNow(entry);
  const details = (): void => openEntrySheet(now());
  const li: HTMLLIElement = row({
    key: entry.name.toLowerCase(),
    title: entry.name,
    sub: entryNotes(entry, said),
    trail: entry.quantity > 1 ? "×" + entry.quantity : "",
    cls: (isTemp(entry.id) ? "pending " : "") + (isNew(entry) ? "new" : ""),
    by: who.who ? el("span", { className: "by" + (who.first ? " first" : "") + (who.last ? " last" : "") }, ...(who.first ? [el("span", {}, who.who, el("br"), addedAt(who.at))] : [])) : undefined,
    end: fixing ? el("span", { className: "change" }, "Edit") : el("span", { className: "box" }),
    tap: fixing ? details : () => {
      toggle(now());
      tick(li, now().checked);
    },
    details,
  });
  if (fixing) li.querySelector<HTMLElement>(".body")!.ariaLabel = `Edit ${entry.name}`;
  else li.querySelector(".body")?.setAttribute("aria-pressed", "false");
  if (isNew(entry)) li.querySelector(".text > span")?.append(el("span", { className: "sr" }, ", new"));
  return li;
}

const WORD: Record<StockState, string> = { UNKNOWN: "", STOCKED: "Have", LOW: "Low", OUT: "Out" };

/** A hint under a Pantry row, from its history: due, or keeps running out. */
interface Hint {
  sub: string;
}

/** The one whose choices are showing. */
let opened = "";

/** How much there is, by how loud the word is: out is big, low is bold, plenty is plain. A tap asks what changed. */
function stapleRow(staple: Staple, hint?: Hint, where = false): HTMLLIElement {
  const listedOn = staple.state === "OUT" ? Object.entries(state.entries).find(([, all]) => all.some((e) => !e.checked && e.itemId === staple.id))?.[0] : undefined;
  const store = state.lists.find((l) => l.id === listedOn)?.name;
  const stands = staple.state === "OUT" ? (store ? `out, on the ${store} list` : "out") : staple.state === "LOW" ? "low" : staple.state === "UNKNOWN" ? "not marked" : "";
  const open = opened === staple.id;
  const li = row({
    key: staple.id,
    title: staple.name,
    sub: [stands, hint?.sub, where && staple.aisle].filter(Boolean).join(", "),
    cls: staple.state.toLowerCase() + (open ? " open" : ""),
    tap: () => ((opened = open ? "" : staple.id), render()),
    details: () => openStapleSheet(staple),
  });
  li.querySelector<HTMLElement>(".body")!.ariaExpanded = String(open);
  if (!open) return li;
  const pick = (words: string, on: boolean, act: () => void): HTMLButtonElement => Object.assign(button("", () => ((opened = ""), on ? render() : act()), words), { ariaPressed: String(on) });
  li.append(el("div", { className: "choose", role: "group", ariaLabel: staple.name },
    pick("Plenty", staple.state === "STOCKED", () => setStock(staple, "STOCKED")),
    pick("Low", staple.state === "LOW", () => setStock(staple, "LOW")),
    pick("Out", staple.state === "OUT", () => setStock(staple, "OUT")),
    button("link", () => ((opened = ""), bought(staple.id)), "Just bought it"),
    button("link", () => openStapleSheet(staple), "Edit")));
  return li;
}

/** Pantry hints, only where there's history behind them; at most three "probably due". */
function pantryHints(): Map<string, Hint> {
  const hints = new Map<string, Hint>();
  for (const s of state.stats.filter(keepsRunningOut)) hints.set(s.id, { sub: "keeps running out" });
  const waiting = listed();
  const due = state.stats.filter((s) => s.due && !waiting.has(s.id) && !hints.has(s.id));
  due.sort((a, b) => (b.daysSinceBought ?? 0) / (b.usualGap ?? 1) - (a.daysSinceBought ?? 0) / (a.usualGap ?? 1));
  for (const s of due.slice(0, 3)) hints.set(s.id, { sub: "probably due" });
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
    end: el("span", { className: "box" }),
    tap: () => {
      tick(li, true);
      pickUp(staple.name);
    },
    label: staple.name + ", low. Tap when it's in the cart.",
    details: () => openStapleSheet(staple),
  });
  return li;
}

/** What's in the cart, crossed out along the top. Tap one to put it back. */
let cartOpen = false;
const CART = 5;
function cartStrip(done: Entry[]): HTMLElement {
  const newest = [...done].sort((a, b) => (b.checkedAt ?? "").localeCompare(a.checkedAt ?? ""));
  const all = cartOpen || done.length <= CART;
  const back = (e: Entry): HTMLButtonElement => {
    const who = other(e.checkedBy);
    const b = button("crossed", () => {
      toggle(lineNow(e));
      view.querySelector<HTMLElement>(`li[data-key="${CSS.escape(e.name.toLowerCase())}"] .body`)?.focus({ preventScroll: true });
    }, el("s", {}, e.name), `Put ${lowered(e.name)} back on the list${who ? `. ${who} got it` : ""}`);
    if (who) b.append(el("small", {}, who));
    return b;
  };
  const works = worksNow(tonightNow().canMake, done);
  return el("div", { className: "cart" }, el("b", {}, "In cart"),
    el("div", {},
      el("p", { className: "got" }, ...(all ? newest.map(back) : [button("crossed", () => ((cartOpen = true), render()), `${done.length} things, last was ${lowered(newest[0]!.name)}`)])),
      ...(works.length ? [el("p", { className: "works" }, `You can make ${named(works.slice(0, 2).map(lowered))} now`)] : [])),
    button("link", clearCart, "Clear"));
}

/** A line of small mono text with a text button at the end. */
export const lead = (words: string, action?: Node, cls = ""): HTMLElement => el("p", { className: "lead " + cls }, words, ...(action ? [action] : []));

function listView(): Node[] {
  // This store's own lines, plus lines on other stores' lists that can be bought here too.
  const own = currentEntries();
  const open = openHere(state.list);
  const done = state.list ? cartHere(state.list) : [];
  const extra = state.settings.showPickups ? pickups() : [];
  const out: Node[] = [];
  if (done.length) out.push(cartStrip(done));
  for (const s of state.shopping.filter((s) => other(s.who))) {
    const mins = Math.round((Date.now() - Date.parse(s.since)) / 60_000);
    out.push(lead(`${s.who} is at ${s.list}` + (mins >= 2 ? `, ${mins} min so far` : ""), undefined, "shopper"));
  }
  const due = state.settings.showDue ? dueHere(state.list) : [];
  if (due.length) out.push(lead(due.length === 1 ? `Probably need ${lowered(due[0]!.name)}` : `${due.length} things you're probably due for`, button("link", () => openReview(due), "Look")));
  const cart = cartLead();
  if (cart) out.push(cart);
  out.push(...(isKrogerList(state.list) ? byKroger(open) : byAisle(open, entryRows)));
  if (!open.length) out.push(empty(done.length ? "That's everything." : "Nothing to buy."));
  if (extra.length) out.push(...section("Low at home", extra.map(pickupRow)));
  out.push(el("p", { className: "lead foot" },
    ...(own.length >= 3 ? [button("link", () => askSetName(open.map((e) => e.name)), "Save as a set")] : []),
    button("link", openKitchen, "History and sets")));
  return out;
}

/** What's left to buy at a store. */
const openHere = (id: string | null): Entry[] => (id ? [...(state.entries[id] ?? []).filter((e) => !e.checked), ...alsoHere(state.entries, state.lists, id)] : []);

function pantryView(): Node[] {
  const hints = pantryHints();
  if (state.find.trim()) return foundView(hints);
  if (!state.pantry.length) return [empty("Nothing in the Pantry yet.")];
  const sort = state.pantrySort;
  // A to Z and by category show each thing's aisle under it, so where it lives is learned by looking.
  const draw = (s: Staple): Node => stapleRow(s, hints.get(s.id), false);
  const group = (rows: Staple[]): Node[] => (sort === "az" ? byLetter(rows, draw) : sort === "category" ? byCategory(rows, draw) : byAisle(rows, (mine) => mine.map(draw)));
  if (state.pantryOnly) return group(state.pantry.filter((s) => s.state === state.pantryOnly));
  const kept = state.pantry.filter((s) => s.staple !== false);
  const unmarked = kept.filter((s) => s.state === "UNKNOWN").length;
  const setup = unmarked ? [lead(`${unmarked} not marked yet`, button("link", haveTheRest, "We have them"))] : [];
  const editor = sort === "category" ? button("link", () => openCategories(), "Edit categories") : button("link", () => openAisles(), "Edit aisles");
  const history = button("link", openKitchen, "History and sets");
  return [...setup, ...group(state.pantry), el("p", { className: "lead foot" }, editor, history)];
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
function tabs(label: string, items: { name: string; on: boolean; pick: () => void }[]): Node {
  const drawn = items.map((t) => Object.assign(button("", t.pick, t.name), { role: "tab", ariaSelected: String(t.on) }));
  return el("div", { role: "tablist", ariaLabel: label }, ...drawn);
}

function title(): Node {
  if (state.view === "home") {
    // With the weather beside it there's no room for the month on a phone.
    const [sky, now] = [skyButton(), new Date()];
    const date = now.toLocaleDateString("en", { weekday: "long", month: "long", day: "numeric" });
    const short = `${now.toLocaleDateString("en", { weekday: "long" })} ${now.getDate()}`;
    return el("div", { className: "today" + (sky.length ? " withsky" : "") }, el("b", { className: "num", ariaHidden: "true" }, bare(Date.now())),
      el("h1", {}, el("span", { className: "sr" }, "Home. "), el("span", { className: "full" }, date), ...(sky.length ? [el("span", { className: "short", ariaHidden: "true" }, short)] : [])), ...sky);
  }
  if (state.view === "kern") return el("h1", { className: "sign" }, panel()?.title ?? "Gemmy");
  if (state.view !== "list") return el("h1", { className: "sign" }, PLACE[state.view]);
  const store = state.lists.find((l) => l.id === state.list);
  const left = openHere(state.list).length;
  return el("div", { className: "store" }, el("h1", { className: "sign" }, store?.name ?? "List"), ...(left ? [el("p", {}, `${left} to go`)] : []));
}

/** The row under the title: the other stores and what's on them, or what's low and out. */
function tabsView(): Node[] {
  if (!state.lists.length || state.locked || (state.view !== "list" && state.view !== "pantry")) return [];
  if (state.view === "list") {
    const others = shownLists().filter((l) => l.id !== state.list);
    if (!others.length) return [];
    return [el("div", { className: "others", role: "group", ariaLabel: "Other stores" }, ...others.map((l) => {
      const waiting = openHere(l.id);
      return button("", () => show("list", l.id), waiting.length === 1 ? `${l.name} has ${lowered(waiting[0]!.name)}` : waiting.length ? `${l.name} has ${waiting.length}` : l.name);
    }))];
  }
  const count = (s: StockState): number => state.pantry.filter((p) => p.state === s).length;
  const filters = (["OUT", "LOW"] as const).filter((s) => count(s));
  if (!filters.length) return [];
  return [tabs("Pantry", [
    { name: "Everything", on: !state.pantryOnly, pick: () => showOnly(null) },
    ...filters.map((s) => ({ name: `${count(s)} ${WORD[s].toLowerCase()}`, on: state.pantryOnly === s, pick: () => showOnly(s) })),
  ])];
}

const VIEWS: Record<View, () => Node[]> = { home: homeView, list: listView, pantry: pantryView, tonight: tonightView, kern: chatView };
/** What each place is called. The assistant's place keeps its old internal name in the code. */
const PLACE: Record<View, string> = { home: "Home", list: "List", pantry: "Pantry", tonight: "Dinner", kern: "Gemmy" };
/** Where Gemmy's own page goes back to. */
let place: View = state.view === "kern" ? "home" : state.view;
/** Along the bottom, everywhere: back to Home, and Gemmy by typing or talking. */
const signedIn = (): boolean => !!kern.token && !kern.refused;
const homeButton = button("gohome", () => (closePanel(), show("home")), "Home");
const askButton = button("asks", () => (signedIn() ? askGemmy() : show("kern")), "Ask Gemmy");
const talkButton = button("talks", () => (signedIn() ? talkGemmy() : show("kern")), icon("mic"), "Talk to Gemmy");
$("places").append(homeButton, askButton, talkButton);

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
  if (state.view !== "kern") place = state.view;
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
  settingsButton.hidden = state.view !== "home";
  edit.hidden = state.view !== "list" || !openHere(state.list).length;
  edit.textContent = fixing ? "Done" : "Edit";
  for (const b of words) b.hidden = !talking || !!sub;
  homeButton.hidden = state.view === "home";
  askButton.hidden = !kern.origin;
  talkButton.hidden = !kern.origin || !micWorks();
  back.hidden = !sub && !talking;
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
  const waiting = state.queue.length;
  status.textContent = state.locked ? "Needs the key" : !state.online ? (waiting ? `Offline, ${waiting} to send` : "Offline") : waiting ? "Saving" : "";
  status.className = state.online && !state.locked ? "wait" : ""; // "Saving" only shows if it takes a while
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
    if (closing) askButton.focus({ preventScroll: true });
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
  const wait = busy() ? 300 : quietUntil - Date.now();
  if (wait > 0) {
    later = window.setTimeout(render, wait);
    return;
  }
  const { view: at, list, pantryOnly, lists, entries, pantry, stats, rhythm, sets, shopping, me, snoozed, settings, online, queue, notice: note } = state;
  const next = JSON.stringify([at, at === "home" || at === "tonight" ? Math.floor(Date.now() / 60_000) : 0, fixing, opened, cartOpen, state.cooking, list, pantryOnly, lists, entries, pantry, stats, rhythm, sets, shopping, me, snoozed, settings, online, queue.length, note?.text, state.find, state.pantrySort, state.tonight, state.locked, state.tickedAt, state.kroger, kern.rev, panels.rev, house.rev, talk.rev, timers.rev, day.rev, remindersLook()]);
  if (next === drawn) return; // nothing on screen would change
  drawn = next;
  const here = `${at} ${list} ${pantryOnly} ${lists.length} ${state.pantrySort} ${at === "kern" ? `${kern.open} ${panel()?.title ?? ""}` : ""}`;
  if (here === scope && state.find !== foundFor) {
    // Typing in the find box: show the matches at once, from the top, no motion.
    foundFor = state.find;
    draw();
    return toTop();
  }
  if (here === scope) return glide();
  foundFor = state.find;
  [fixing, opened, cartOpen] = [false, "", false]; // another place, or another store
  const wasChat = scope.startsWith("kern ");
  scope = here;
  draw();
  if (at === "kern") {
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
