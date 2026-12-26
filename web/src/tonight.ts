// Dinner: what we're having, and what we could make from what the Pantry says
// we have. The ranking is the server's (recipes.rs), with no model in it; this
// file draws it and queues changes like every other tap.
import { addTo, commit, drawAgain, mainStore, removeEntry, setStock, show } from "./actions";
import { api, HttpError } from "./api";
import { button, el } from "./dom";
import { safeHref } from "./markdown";
import { notify } from "./notice";
import { empty, lead } from "./render";
import { close, field, open } from "./sheet";
import { speak } from "./live";
import { bare, lowered, named } from "./signs";
import { save, state, today } from "./state";
import { homeOf } from "./stores";
import type { Entry, Need, Recipe, RecipeDraft, RecipeLine, Staple } from "./types";

const NEED: Record<Need, string> = { have: "", low: "Low", missing: "Out", check: "Check", untracked: "" };
const NEED_CLS: Record<Need, string> = { have: "stocked", low: "low", missing: "out", check: "check", untracked: "untracked" };

/** Tonight's data for today (yesterday's pick doesn't carry over). */
export function tonightNow(): { pick: Recipe | null; canMake: Recipe[] } {
  const t = state.tonight;
  if (!t) return { pick: null, canMake: [] };
  return { pick: t.day === today() ? t.pick : null, canMake: t.canMake };
}

const names = (lines: RecipeLine[], need: Need, most = 3): string => {
  const words = lines.filter((l) => l.need === need && l.item).map((l) => l.item!.name.toLowerCase());
  const shown = words.slice(0, most).join(", ");
  return words.length > most ? `${shown} +${words.length - most}` : shown;
};

/** One sentence on how a recipe stands. */
function standing(r: Recipe): string {
  if (r.status === "ready") return r.low ? `Ready, uses up ${names(r.lines, "low")}` : "Ready";
  if (r.status === "check") return `Check ${names(r.lines, "check")}`;
  return `Needs ${names(r.lines, "missing")}` + (r.check ? `. Check ${names(r.lines, "check")}` : "");
}

/** Already waiting on a list (by item), so it isn't added twice. */
function listedEntry(itemId: string, name: string): Entry | undefined {
  return Object.values(state.entries)
    .flat()
    .find((e) => !e.checked && (e.itemId === itemId || e.name.toLowerCase() === name.toLowerCase()));
}

/** What's out and not on a list yet. */
const toBuy = (r: Recipe): RecipeLine[] => r.lines.filter((l) => l.need === "missing" && l.item && !listedEntry(l.item.id, l.item.name));

/** Out things go on their usual store's list (else the main one), through the normal queued add. */
function addMissing(r: Recipe): void {
  const added: Entry[] = [];
  for (const l of toBuy(r)) {
    const usual = l.item!.usualListId;
    const listId = usual && state.lists.some((s) => s.id === usual) ? usual : mainStore()?.id;
    const entry = listId ? addTo(listId, l.item!.name) : undefined;
    if (entry) added.push(entry);
  }
  if (!added.length) return notify("Nothing to add.");
  notify(added.length === 1 ? `${added[0]!.name} added to the list` : `${added.length} things added to the list`, () => added.forEach(removeEntry));
}

export function pick(r: Recipe): void {
  const day = today();
  state.tonight = { day, pick: r, canMake: state.tonight?.canMake ?? [r] };
  commit({ op: "tonight", day, recipeId: r.id });
}

function notTonight(): void {
  const day = today();
  if (state.tonight) state.tonight = { ...state.tonight, day, pick: null };
  commit({ op: "tonight", day, recipeId: null });
}

const draftOf = (r: Recipe): RecipeDraft => ({ name: r.name, ingredients: r.lines.map((l) => l.line), steps: r.steps, serves: r.serves, sourceUrl: r.sourceUrl, minutes: r.minutes ?? null });

/** Saved on the phone at once; the server matches its lines to the Pantry when it gets it. */
function saveRecipe(draft: RecipeDraft, id?: string): void {
  const tmp = id ? undefined : "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  const local: Recipe = {
    id: id ?? tmp!,
    name: draft.name,
    lines: draft.ingredients.map((line) => ({ line, need: "untracked", optional: false, item: null })),
    steps: draft.steps,
    serves: draft.serves,
    sourceUrl: draft.sourceUrl,
    minutes: draft.minutes ?? null,
    example: false,
    lastMade: null,
    status: "check",
    have: 0,
    low: 0,
    missing: 0,
    check: 0,
    untracked: draft.ingredients.length,
  };
  const t = state.tonight ?? { day: today(), pick: null, canMake: [] };
  state.tonight = { ...t, canMake: [...t.canMake.filter((r) => r.id !== local.id), local] };
  commit({ op: "recipe", tmp, id, body: draft });
}

function deleteRecipe(r: Recipe): void {
  const t = state.tonight;
  if (t) state.tonight = { ...t, pick: t.pick?.id === r.id ? null : t.pick, canMake: t.canMake.filter((x) => x.id !== r.id) };
  commit({ op: "recipeDel", id: r.id });
  notify(`Deleted ${r.name}`, () => saveRecipe(draftOf(r)));
}

function addExamples(): void {
  commit({ op: "examples" });
  notify("Adding the example recipes");
}

/** What it's made of, joined to it: a line under what's in the house, dots under what might be, a gap for what isn't. */
function joined(r: Recipe): HTMLElement {
  const order: Need[] = ["have", "low", "check", "missing"];
  const seen = new Set<string>();
  const parts = r.lines.filter((l) => l.item && order.includes(l.need) && !seen.has(l.item.id) && seen.add(l.item.id)).sort((a, b) => order.indexOf(a.need) - order.indexOf(b.need));
  const words = (l: RecipeLine): string => {
    const n = lowered(l.item!.name);
    return l.need === "missing" ? `no ${n}` : l.need === "check" ? `${n}?` : l.need === "low" ? `${n}, low` : n;
  };
  return el("p", { className: "joined" }, ...parts.map((l) => el("span", { className: l.need }, words(l))));
}

/** The store whose list this is waiting on, by name. */
const listedAt = (itemId: string, name: string): string | undefined => {
  const e = listedEntry(itemId, name);
  return e && state.lists.find((x) => x.id === homeOf(state.entries, e))?.name;
};

/** "On the Fred Meyer list: eggs", for what's missing and already listed. */
function waiting(r: Recipe): string {
  const on = r.lines.flatMap((l) => {
    const store = l.need === "missing" && l.item ? listedAt(l.item.id, l.item.name) : undefined;
    return store ? [{ name: l.item!.name, store }] : [];
  });
  const [first] = on;
  if (!first || on.some((x) => x.store !== first.store)) return "";
  return `On the ${first.store} list: ${named(on.map((x) => lowered(x.name)), 3)}`;
}

/** Make it now: Home shows it a step at a time. It becomes tonight's if it wasn't. */
export function cook(r: Recipe): void {
  if (tonightNow().pick?.id !== r.id) pick(r);
  state.cooking = { day: today(), name: r.name, step: 0 };
  save();
  show("home");
}

/** Where you are in it, or null. By name: a recipe saved a moment ago gets its real id later. */
export function cookingNow(): { recipe: Recipe; step: number } | null {
  const c = state.cooking;
  const r = tonightNow().pick;
  if (!c || !r || c.day !== today() || c.name !== r.name || !r.steps.length) return null;
  return { recipe: r, step: Math.min(c.step, r.steps.length - 1) };
}

/** On to that step; null is done cooking. */
export function stepTo(step: number | null): void {
  const was = state.cooking;
  state.cooking = was && step !== null ? { ...was, step } : null;
  save();
  if (step === null) notify("All done", () => ((state.cooking = was), save(), show("home")));
  else {
    speak(tonightNow().pick?.steps[step] ?? "");
    drawAgain();
  }
}

const howLong = (r: Recipe): string => [r.minutes ? `${r.minutes} min` : "", r.serves && `serves ${r.serves}`].filter(Boolean).join(", ");

/** The one to make: as big as a menu board, with what it's made of and when you'd eat. */
function firstDish(r: Recipe, picked: boolean): HTMLElement {
  const buy = toBuy(r);
  const facts = [
    ...(r.minutes ? [el("b", {}, `Start now, eat about ${bare(Date.now() + r.minutes * 60_000)}`)] : []),
    ...[howLong(r), waiting(r)].filter(Boolean).map((w) => el("span", {}, w)),
  ];
  const name = button("dishname", () => openRecipe(r), el("h2", { className: "bill" + (r.name.length > 24 ? " long" : "") }, r.name));
  const also = [
    ...(buy.length ? [button("link", () => addMissing(r), buy.length === 1 ? `Add ${lowered(buy[0]!.item!.name)} to the list` : `Add ${buy.length} things to the list`)] : []),
    ...(picked ? [button("link", notTonight, "Not tonight")] : []),
  ];
  return el("section", { className: "dish first" },
    ...(picked ? [el("p", { className: "k" }, "Tonight")] : []),
    name, joined(r),
    el("div", { className: "dishfoot" }, el("p", { className: "facts" }, ...facts), r.steps.length ? button("btn food", () => cook(r), "Cook", `Cook ${r.name}`) : button("btn food", () => openRecipe(r), "Recipe")),
    ...(also.length ? [el("div", { className: "also" }, ...also)] : []));
}

function dish(r: Recipe): HTMLElement {
  const buy = toBuy(r);
  const said = waiting(r);
  const name = button("dishname", () => openRecipe(r), el("h2", { className: "bill" }, r.name));
  return el("section", { className: "dish" }, name, joined(r),
    ...(said ? [el("p", { className: "facts" }, said)] : []),
    ...(buy.length ? [button("link", () => addMissing(r), buy.length === 1 ? `Add ${lowered(buy[0]!.item!.name)}` : `Add ${buy.length} things`)] : []));
}

/** Something low goes on a list without a trip to the Pantry. */
function addShort(s: Staple): void {
  const id = s.usualListId && state.lists.some((l) => l.id === s.usualListId) ? s.usualListId : mainStore()?.id;
  const was = s.state;
  const entry = id ? addTo(id, s.name) : undefined;
  if (entry) notify(`Added ${lowered(s.name)}`, () => (removeEntry(entry), was === "LOW" && setStock(s, "LOW")));
}

/** What's out or low: the word is as big as the trouble. */
const SHORT = 8;
function shortShelf(): Node[] {
  if (!state.pantry.length) return [];
  const short = state.pantry.filter((s) => s.state === "OUT" || s.state === "LOW").sort((a, b) => Number(b.state === "OUT") - Number(a.state === "OUT") || a.name.localeCompare(b.name));
  const rest = short.length > SHORT ? `${short.length - SHORT} more` : short.length ? "" : "Nothing's low.";
  return [el("section", { className: "shelf" },
    ...short.slice(0, SHORT).map((s) => {
      const store = listedAt(s.id, s.name);
      return el("div", { className: "have " + s.state.toLowerCase() }, el("b", { className: "sign" }, s.name),
        el("p", {}, `${s.state === "OUT" ? "out" : "low"}${store ? `, on the ${store} list` : ""}`), ...(store ? [] : [button("btn line", () => addShort(s), "Add to list", `Add ${s.name} to the list`)]));
    }),
    el("div", { className: "also" }, el("p", { className: "facts" }, rest), button("link", () => show("pantry"), "The whole pantry")))];
}

export function tonightView(): Node[] {
  const { pick: chosen, canMake } = tonightNow();
  if (!canMake.length) {
    return [
      empty("No recipes yet."),
      button("wide accent", openAddRecipe, "Add a recipe"),
      button("wide", addExamples, "Add example recipes"),
      ...shortShelf(),
    ];
  }
  const first = chosen ?? canMake[0]!;
  const others = canMake.filter((r) => r.id !== first.id);
  return [firstDish(first, !!chosen), ...others.map(dish), lead("", button("link", openAddRecipe, "Add a recipe"), "foot"), ...shortShelf()];
}

/** A recipe: how it stands, its lines and steps, and what to do with it. */
export function openRecipe(r: Recipe): void {
  const picked = tonightNow().pick?.id === r.id;
  const buy = toBuy(r);
  const link = safeHref(r.sourceUrl);
  const facts = [r.minutes && `${r.minutes} min`, r.serves && `serves ${r.serves}`, r.example && "example", r.lastMade && `last made ${new Date(r.lastMade + "T12:00").toLocaleDateString("en", { month: "long", day: "numeric" })}`].filter(Boolean).join(", ").replace(/^./, (c) => c.toUpperCase());
  open(
    r.name,
    ...(facts ? [el("p", { className: "count" }, facts)] : []),
    el("p", { className: "review" }, standing(r)),
    el("h4", {}, "Ingredients"),
    el("ul", { className: "lines" }, ...r.lines.map((l) => el("li", { className: "hist " + NEED_CLS[l.need] }, el("span", { className: "text" }, el("span", {}, l.line)), el("span", { className: "trail" }, NEED[l.need])))),
    ...(r.steps.length ? [el("h4", {}, "Steps"), el("ol", { className: "steps" }, ...r.steps.map((s) => el("li", {}, s)))] : []),
    ...(link ? [el("a", { className: "wide", href: link, target: "_blank", rel: "noopener noreferrer", referrerPolicy: "no-referrer" }, "Open the original")] : []),
    ...(r.steps.length ? [button("wide accent food", () => (close(), cook(r)), "Cook")] : []),
    picked ? button("wide", () => (notTonight(), close()), "Not tonight") : button("wide", () => (pick(r), close()), "Have it tonight"),
    ...(buy.length ? [button("wide", () => (addMissing(r), close()), buy.length === 1 ? "Add the missing one to the list" : `Add ${buy.length} missing to the list`)] : []),
    button("wide", () => openRecipeForm(draftOf(r), r.id), "Edit"),
    button("wide danger", () => (deleteRecipe(r), close()), "Delete recipe"),
  );
}

const lines = (text: string): string[] => text.split("\n").map((l) => l.trim()).filter(Boolean);

/** Type one in, or look over an imported one before it's saved. */
export function openRecipeForm(draft: RecipeDraft, id?: string): void {
  const name = el("input", { type: "text", value: draft.name, maxLength: 120, placeholder: "Taco night", autocapitalize: "sentences" });
  const serves = el("input", { type: "text", value: draft.serves, maxLength: 40, placeholder: "4", inputMode: "text" });
  const minutes = el("input", { type: "text", value: draft.minutes ? String(draft.minutes) : "", maxLength: 4, placeholder: "25", inputMode: "numeric" });
  const ingredients = el("textarea", { value: draft.ingredients.join("\n"), rows: 8, placeholder: "2 cups flour\n1 cup milk\n2 eggs", ariaLabel: "Ingredients, one per line" });
  const steps = el("textarea", { value: draft.steps.join("\n"), rows: 6, placeholder: "One step per line", ariaLabel: "Steps, one per line" });
  const problem = el("p", { className: "count problem", role: "alert" });
  const done = (): void => {
    if (!name.value.trim()) {
      problem.textContent = "Give it a name.";
      return name.focus();
    }
    const mins = minutes.value.trim() ? Number(minutes.value.trim()) : null;
    if (mins !== null && !(Number.isInteger(mins) && mins >= 1 && mins <= 1440)) {
      problem.textContent = "Put the time in minutes, like 25.";
      return minutes.focus();
    }
    const taken = tonightNow().canMake.some((r) => r.id !== id && r.name.trim().toLowerCase() === name.value.trim().toLowerCase());
    if (taken) {
      problem.textContent = "There's already a recipe by that name.";
      return name.focus();
    }
    // Renamed while it's being cooked: the steps on Home follow it.
    if (id && state.cooking?.name === draft.name) state.cooking.name = name.value.trim();
    const t = state.tonight?.pick;
    if (id && t?.id === id) t.name = name.value.trim();
    saveRecipe({ name: name.value.trim(), serves: serves.value.trim(), ingredients: lines(ingredients.value), steps: lines(steps.value), sourceUrl: draft.sourceUrl, minutes: mins }, id);
    close();
  };
  const form = el(
    "form",
    {},
    field("Name", name),
    field("Serves", serves),
    field("Minutes to make", minutes),
    el("h4", {}, "Ingredients"),
    ingredients,
    el("h4", {}, "Steps"),
    steps,
    problem,
    button("wide accent", done, "Save"),
  );
  form.onsubmit = (event) => (event.preventDefault(), done());
  open(id ? "Edit recipe" : draft.sourceUrl ? "Check and save" : "New recipe", form);
}

/** Paste a link (read on the server from the page's recipe data), or type one in. */
export function openAddRecipe(): void {
  const url = el("input", { type: "url", placeholder: "https://…", enterKeyHint: "go", autocapitalize: "none", ariaLabel: "Recipe link" });
  const said = el("p", { className: "count" });
  const go = el("button", { type: "submit", className: "wide accent" }, "Import");
  const read = async (): Promise<void> => {
    if (!url.value.trim()) return url.focus();
    if (!state.online) {
      said.textContent = "You're offline. Try again later.";
      return;
    }
    go.disabled = true;
    said.textContent = "Reading the page…";
    try {
      openRecipeForm(await api.importRecipe(url.value.trim()));
    } catch (e) {
      said.textContent = e instanceof HttpError && e.detail ? e.detail.charAt(0).toUpperCase() + e.detail.slice(1) + "." : "Couldn't read that page.";
      go.disabled = false;
    }
  };
  const form = el("form", { className: "import" }, el("div", { className: "newaisle" }, url), go, said);
  form.onsubmit = (event) => (event.preventDefault(), void read());
  const hasExamples = tonightNow().canMake.some((r) => r.example);
  open(
    "Add a recipe",
    form,
    button("wide", () => openRecipeForm({ name: "", ingredients: [], steps: [], serves: "", sourceUrl: "" }), "Type one in"),
    ...(hasExamples ? [] : [button("link back", () => (addExamples(), close()), "Add example recipes")]),
  );
}
