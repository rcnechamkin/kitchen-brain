// The state of checking one scanned receipt. Pure: nothing here touches the page or the network.
// Every change is local until Confirm; each one can be taken back.
import type { ConfirmBody, ConfirmLine, ConfirmResult, ScanLine, ScanProposal } from "./types";

export type Choice = { action: "item"; itemId: string; itemName: string } | { action: "ignore" } | { action: "new"; itemName: string };

export interface Edit {
  choice?: Choice;
  name?: string;
  quantity?: number;
  priceCents?: number | null;
  remember?: boolean;
}

export interface Review {
  proposal: ScanProposal;
  edits: Record<number, Edit>;
  retailer: string | null;
  purchasedAt: string | null;
  past: { edits: Record<number, Edit>; retailer: string | null; purchasedAt: string | null }[];
}

export function start(proposal: ScanProposal): Review {
  return { proposal, edits: {}, retailer: proposal.retailer, purchasedAt: proposal.purchasedAt, past: [] };
}

function snap(r: Review): Review["past"][number] {
  return { edits: structuredClone(r.edits), retailer: r.retailer, purchasedAt: r.purchasedAt };
}

function change(r: Review, f: (next: Review) => void): Review {
  const next: Review = { ...r, edits: structuredClone(r.edits), past: [...r.past, snap(r)] };
  f(next);
  return next;
}

/** Take back the last change. */
export function undo(r: Review): Review {
  const last = r.past.at(-1);
  return last ? { ...r, ...last, past: r.past.slice(0, -1) } : r;
}

export const setChoice = (r: Review, n: number, choice: Choice): Review => change(r, (x) => void (x.edits[n] = { ...x.edits[n], choice }));
export const ignoreLine = (r: Review, n: number): Review => setChoice(r, n, { action: "ignore" });
export const newItem = (r: Review, n: number, itemName: string): Review => setChoice(r, n, { action: "new", itemName: itemName.trim() });
export const chooseItem = (r: Review, n: number, itemId: string, itemName: string): Review => setChoice(r, n, { action: "item", itemId, itemName });
export const fixLine = (r: Review, n: number, fix: { name?: string; quantity?: number; priceCents?: number | null }): Review =>
  change(r, (x) => void (x.edits[n] = { ...x.edits[n], ...fix }));
export const setRemember = (r: Review, n: number, remember: boolean): Review => change(r, (x) => void (x.edits[n] = { ...x.edits[n], remember }));
export const resetLine = (r: Review, n: number): Review =>
  change(r, (x) => {
    delete x.edits[n];
  });
export const setStore = (r: Review, retailer: string | null): Review => change(r, (x) => void (x.retailer = retailer));
export const setDay = (r: Review, purchasedAt: string | null): Review => change(r, (x) => void (x.purchasedAt = purchasedAt));

/** "Natural Grocers" -> "natural_grocers"; the server's key for a store. */
export function retailerKey(name: string): string | null {
  const k = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return k && k.length <= 40 ? k : null;
}

export interface Shown {
  line: ScanLine;
  name: string;
  quantity: number;
  priceCents: number | null;
  /** What the line is taken to be now: an item, "ignore", "new", or nothing yet. */
  choice: Choice | null;
  /** Fine as it stands: the person decided, or the server was certain and nothing flags it. */
  settled: boolean;
  edited: boolean;
}

export function shown(r: Review, line: ScanLine): Shown {
  const e = r.edits[line.n];
  let choice: Choice | null = e?.choice ?? null;
  if (!choice) {
    if (line.ignored) choice = { action: "ignore" };
    else if (line.item) choice = { action: "item", itemId: line.item.id, itemName: line.item.name };
  }
  const decided = Boolean(e?.choice);
  const settled = decided || line.ignored || (line.certain && line.item !== null && line.flags.length === 0);
  return { line, name: e?.name ?? line.name, quantity: e?.quantity ?? line.quantity, priceCents: e && "priceCents" in e ? (e.priceCents ?? null) : line.priceCents, choice, settled, edited: Boolean(e) };
}

/** Lines to look at first (not settled), then the rest, each group in receipt order. */
export function ordered(r: Review): Shown[] {
  const all = r.proposal.lines.map((l) => shown(r, l));
  return [...all.filter((s) => !s.settled), ...all.filter((s) => s.settled)];
}

export interface Problems {
  /** Stops Confirm: the server needs these. */
  needs: ("store" | "date")[];
  /** Worth a look but does not stop it. */
  notes: string[];
}

export function problems(r: Review): Problems {
  const needs: Problems["needs"] = [];
  if (!r.retailer) needs.push("store");
  if (!r.purchasedAt) needs.push("date");
  const notes: string[] = [];
  const p = r.proposal;
  if (p.checks.date === "odd" && r.purchasedAt === p.purchasedAt) notes.push("The date looks odd. Check it.");
  if (p.checks.arithmetic === "off") notes.push("Prices don't add up to the total. Check the marked lines.");
  return { needs, notes };
}

/** "Looks right" only when nothing needs a look; otherwise "Confirm". */
export function confirmLabel(r: Review): string {
  const pr = problems(r);
  const clean = pr.needs.length === 0 && pr.notes.length === 0 && ordered(r).every((s) => s.settled);
  return clean ? "Looks right" : "Confirm";
}

/** How many lines still have no answer (they would be left out, which means ignored). */
export function unanswered(r: Review): number {
  return ordered(r).filter((s) => !s.choice).length;
}

export function confirmBody(r: Review): ConfirmBody {
  const lines: ConfirmLine[] = [];
  for (const s of ordered(r).sort((a, b) => a.line.n - b.line.n)) {
    const e = r.edits[s.line.n];
    const extra: { name?: string; quantity?: number; priceCents?: number | null } = {};
    if (e?.name !== undefined && e.name !== s.line.name) extra.name = e.name;
    if (e?.quantity !== undefined && e.quantity !== s.line.quantity) extra.quantity = e.quantity;
    if (e && "priceCents" in e && e.priceCents !== s.line.priceCents) extra.priceCents = e.priceCents ?? null;
    const remember = e?.remember ? { remember: true } : {};
    const c = s.choice;
    if (!c) continue;
    if (c.action === "item") lines.push({ n: s.line.n, action: "item", itemId: c.itemId, ...extra, ...remember });
    else if (c.action === "ignore") lines.push({ n: s.line.n, action: "ignore", ...remember });
    else lines.push({ n: s.line.n, action: "new", itemName: c.itemName, ...extra });
  }
  return { retailer: r.retailer, purchasedAt: r.purchasedAt, time: r.proposal.time, totalCents: r.proposal.totalCents, lines };
}

/** "6 bought, 2 ticked off the list" */
export function resultWords(res: ConfirmResult): string {
  if (res.duplicate) return "Already added. Nothing twice.";
  const parts: string[] = [];
  if (res.counts.bought) parts.push(`${res.counts.bought} bought`);
  if (res.ticked.length) parts.push(`${res.ticked.length} ticked off the list`);
  if (res.counts.covered) parts.push(`${res.counts.covered} already logged`);
  return parts.length ? parts.join(", ") : "Nothing new to add";
}

/** The word on a scan in the Kitchen sheet's list. */
export function stateWord(state: string): string {
  return (
    { queued: "Waiting", reading: "Reading the photo", extracting: "Sorting the lines", ready: "Ready to check", failed: "Couldn't read it" } as Record<string, string>
  )[state] ?? state;
}
/** "3.49" or "$3.49" -> 349; "" -> null (unknown); anything else -> undefined (refused). */
export function parsePrice(text: string): number | null | undefined {
  const t = text.trim().replace(/^\$/, "");
  if (!t) return null;
  if (!/^\d{1,5}(\.\d{1,2})?$/.test(t)) return undefined;
  return Math.round(Number(t) * 100);
}

