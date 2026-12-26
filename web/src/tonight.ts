// Tonight: what we're having, and what we could make from what the Pantry says
// we have. The ranking is the server's (recipes.rs), with no model in it; this
// file draws it and queues changes like every other tap.
import { addTo, commit, mainStore, removeEntry } from "./actions";
import { api, HttpError } from "./api";
import { button, el } from "./dom";
import { safeHref } from "./markdown";
import { notify } from "./notice";
import { empty, lead, row, section } from "./render";
import { close, field, open } from "./sheet";
import { state, today } from "./state";
import type { Entry, Need, Recipe, RecipeDraft, RecipeLine } from "./types";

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
  if (r.status === "ready") return r.low ? `Ready · uses up ${names(r.lines, "low")}` : "Ready";
  if (r.status === "check") return `Check ${names(r.lines, "check")}`;
  return `Needs ${names(r.lines, "missing")}` + (r.check ? ` · check ${r.check}` : "");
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

const draftOf = (r: Recipe): RecipeDraft => ({ name: r.name, ingredients: r.lines.map((l) => l.line), steps: r.steps, serves: r.serves, sourceUrl: r.sourceUrl });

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

function lineRow(l: RecipeLine): HTMLLIElement {
  return row({
    key: "line " + l.line.toLowerCase(),
    title: l.line,
    sub: l.need === "missing" && l.item && listedEntry(l.item.id, l.item.name) ? "On the list" : "",
    trail: NEED[l.need],
    cls: NEED_CLS[l.need],
  });
}

function recipeRow(r: Recipe): HTMLLIElement {
  const picked = tonightNow().pick?.id === r.id;
  return row({
    key: "recipe " + r.id,
    title: r.name,
    sub: standing(r) + (r.example ? " · Example" : ""),
    cls: "recipe " + r.status,
    tap: () => openRecipe(r),
    more: () => [
      picked ? { label: "Not tonight", act: notTonight } : { label: "Make it tonight", act: () => pick(r) },
      ...(toBuy(r).length ? [{ label: "Add what's missing", act: () => addMissing(r) }] : []),
      { label: "Edit", act: () => openRecipeForm(draftOf(r), r.id) },
      { label: "Delete", act: () => deleteRecipe(r), cls: "danger" },
    ],
    details: () => openRecipe(r),
  });
}

export function tonightView(): Node[] {
  const { pick: chosen, canMake } = tonightNow();
  if (!canMake.length) {
    return [
      empty("No recipes yet."),
      button("wide accent", openAddRecipe, "Add a recipe"),
      button("wide", addExamples, "Add example recipes"),
    ];
  }
  const out: Node[] = [];
  if (chosen) {
    const buy = toBuy(chosen);
    out.push(...section(chosen.name, chosen.lines.map(lineRow), button("link", () => openRecipe(chosen), "Steps")));
    if (buy.length) out.push(lead(buy.length === 1 ? "One thing to buy" : `${buy.length} things to buy`, button("link", () => addMissing(chosen), "Add to list")));
    out.push(lead("", button("link", notTonight, "Not tonight"), "foot"));
  }
  const others = canMake.filter((r) => r.id !== chosen?.id);
  if (others.length) out.push(...section(chosen ? "Or" : "What can we make", others.map(recipeRow)));
  out.push(lead("", button("link", openAddRecipe, "Add a recipe"), "foot"));
  return out;
}

/** A recipe: how it stands, its lines and steps, and what to do with it. */
export function openRecipe(r: Recipe): void {
  const picked = tonightNow().pick?.id === r.id;
  const buy = toBuy(r);
  const link = safeHref(r.sourceUrl);
  const facts = [r.serves && `Serves ${r.serves}`, r.example && "Example", r.lastMade && `Last made ${r.lastMade}`].filter(Boolean).join(" · ");
  open(
    r.name,
    ...(facts ? [el("p", { className: "count" }, facts)] : []),
    el("p", { className: "review" }, standing(r)),
    el("h4", {}, "Ingredients"),
    el("ul", { className: "lines" }, ...r.lines.map((l) => el("li", { className: "hist " + NEED_CLS[l.need] }, el("span", { className: "text" }, el("span", {}, l.line)), el("span", { className: "trail" }, NEED[l.need])))),
    ...(r.steps.length ? [el("h4", {}, "Steps"), el("ol", { className: "steps" }, ...r.steps.map((s) => el("li", {}, s)))] : []),
    ...(link ? [el("a", { className: "wide", href: link, target: "_blank", rel: "noopener noreferrer", referrerPolicy: "no-referrer" }, "Open the original")] : []),
    picked ? button("wide", () => (notTonight(), close()), "Not tonight") : button("wide accent", () => (pick(r), close()), "Make it tonight"),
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
  const ingredients = el("textarea", { value: draft.ingredients.join("\n"), rows: 8, placeholder: "2 cups flour\n1 cup milk\n2 eggs", ariaLabel: "Ingredients, one per line" });
  const steps = el("textarea", { value: draft.steps.join("\n"), rows: 6, placeholder: "One step per line", ariaLabel: "Steps, one per line" });
  const problem = el("p", { className: "count problem", role: "alert" });
  const done = (): void => {
    if (!name.value.trim()) {
      problem.textContent = "Give it a name.";
      return name.focus();
    }
    const taken = tonightNow().canMake.some((r) => r.id !== id && r.name.trim().toLowerCase() === name.value.trim().toLowerCase());
    if (taken) {
      problem.textContent = "There's already a recipe by that name.";
      return name.focus();
    }
    saveRecipe({ name: name.value.trim(), serves: serves.value.trim(), ingredients: lines(ingredients.value), steps: lines(steps.value), sourceUrl: draft.sourceUrl }, id);
    close();
  };
  const form = el(
    "form",
    {},
    field("Name", name),
    field("Serves", serves),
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
      said.textContent = "Importing needs a connection.";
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
