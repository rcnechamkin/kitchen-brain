// What a turn did or found (`results` on the `done` reply), and the words the thread says about it. No DOM, no network.
// The server builds `results` from tool outcomes, never from model text (Kern ADR-0039). A server without them sends none, and the
// reply is then shown as plain words: no tick, no actions. Shapes: docs/kern-tab.md.

export interface ResultRow {
  label: string;
  state?: string;
  detail?: string;
  value?: number;
  missing?: string[];
  /** A sentence that does the next thing ("add carrots to the list"): sent as the person's own message, once. */
  send?: string;
  sent?: boolean;
  start?: string;
  end?: string;
  allDay?: boolean;
  calendar?: string;
  scope?: string;
}

export interface Result {
  kind: string;
  action?: string;
  title?: string;
  rows: ResultRow[];
  more?: number;
  undo?: { token: string; expiresAt?: string; label?: string };
  /** Set here once Undo was answered, or failed: the sentence that replaces the block's own. */
  after?: { line: string; kept?: boolean };
}

const MAX_BLOCKS = 6;
const MAX_ROWS = 30;
/** Longest label kept: a server that doesn't clip can't fill the screen or the phone's storage. */
const CLIP = 120;

const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
export const clip = (v: unknown, max = CLIP): string => {
  const s = typeof v === "string" ? v.replace(/\s+/g, " ").trim() : "";
  return s.length > max ? s.slice(0, max - 1).trimEnd() + "…" : s;
};
const set = <T extends object>(o: T): T => {
  for (const k of Object.keys(o) as (keyof T)[]) if (o[k] === "" || o[k] === undefined) delete o[k];
  return o;
};

function readRow(raw: unknown): ResultRow | null {
  const r = obj(raw);
  const label = clip(r.label);
  if (!label) return null;
  const missing = arr(r.missing).map((m) => clip(m, 40)).filter(Boolean).slice(0, 5);
  return set<ResultRow>({
    label,
    state: clip(r.state, 20),
    detail: clip(r.detail),
    value: typeof r.value === "number" ? r.value : undefined,
    missing: missing.length ? missing : undefined,
    send: clip(r.send, 200),
    start: clip(r.start, 40),
    end: clip(r.end, 40),
    allDay: r.allDay === true ? true : undefined,
    calendar: clip(r.calendar, 60),
    scope: clip(r.scope, 20),
  });
}

export function readResults(raw: unknown): Result[] {
  const out: Result[] = [];
  let rows = 0;
  for (const item of arr(raw).slice(0, MAX_BLOCKS)) {
    const b = obj(item);
    const kind = clip(b.kind, 20);
    if (!kind) continue;
    const all = arr(b.rows).map(readRow).filter((r): r is ResultRow => !!r);
    const kept = all.slice(0, MAX_ROWS - rows);
    rows += kept.length;
    const undo = obj(b.undo);
    const token = clip(undo.token, 200);
    const more = (typeof b.more === "number" && b.more > 0 ? b.more : 0) + (all.length - kept.length);
    out.push(
      set<Result>({
        kind,
        action: clip(b.action, 20),
        title: clip(b.title, 60),
        rows: kept,
        more: more || undefined,
        undo: token ? set({ token, expiresAt: clip(undo.expiresAt, 40), label: clip(undo.label, 30) }) : undefined,
      }),
    );
  }
  return out;
}

// ---- what counts --------------------------------------------------------------

const WRITES = new Set(["list", "device", "memory", "request"]);
export const isWrite = (r: Result): boolean => WRITES.has(r.kind);
/** Did this block change something, or might it have? */
export const changedSomething = (r: Result): boolean => isWrite(r) && (!r.rows.length || r.rows.some((x) => x.state !== "failed" && x.state !== "already"));
const fine = (x: ResultRow): boolean => !x.state || x.state === "done" || x.state === "already";

/** Simply done: everything asked to change did. Asking for a film is not the film arriving, so a request never counts. */
export const allDone = (results: Result[]): boolean => {
  const writes = results.filter(isWrite);
  return !!writes.length && writes.every((r) => r.kind !== "request" && !r.after && r.rows.length > 0 && r.rows.every(fine));
};

// ---- words ----------------------------------------------------------------------

const lower = (s: string): string => (/^[A-Z][a-z]/.test(s) ? s.charAt(0).toLowerCase() + s.slice(1) : s);
const upper = (s: string): string => s.charAt(0).toUpperCase() + s.slice(1);
const names = (rows: ResultRow[]): string => (rows.length > 2 ? `${rows.length} things` : rows.map((r) => lower(r.label)).join(" and "));
const NUM = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
const num = (n: number): string => NUM[n] ?? String(n);
const lights = (rows: ResultRow[]): boolean => rows.every((r) => /light|lamp|bulb/i.test(r.label));
const things = (rows: ResultRow[], n: number): string => (lights(rows) ? (n === 1 ? "light" : "lights") : n === 1 ? "thing" : "things");
/** Where a level was put: "30%". Color warmth has a number too, but nobody says it. */
const levelOf = (r: Result, x: ResultRow): string => (x.value !== undefined && (r.action === "brightness" || r.action === "volume") ? `${x.value}%` : "");
const deviceWord = (action: string | undefined): string => (action === "on" ? "on" : action === "off" ? "off" : "changed");

/** The one sentence over a block; "" when its rows say it on their own. */
export function outcomeLine(r: Result): string {
  if (r.after) return r.after.line;
  if (!isWrite(r) || !r.rows.length) return "";
  const total = r.rows.length + (r.more ?? 0);
  const done = r.rows.filter((x) => !x.state || x.state === "done");
  const failed = r.rows.filter((x) => x.state === "failed");
  const unsure = r.rows.filter((x) => x.state === "unsure");
  const one = total === 1 ? r.rows[0]! : null;
  const store = r.title ? ` ${r.title}` : " the list";
  switch (r.kind) {
    case "list": {
      const off = r.action === "remove";
      if (one) {
        const n = one.label;
        if (one.state === "already") return `${upper(n)} was already on${store}.`;
        if (one.state === "failed") return `Couldn't ${off ? "remove" : "add"} ${lower(n)}.`;
        if (one.state === "unsure") return `${upper(n)} may not have been ${off ? "removed" : "added"}.`;
        return off ? `Took ${lower(n)} off${store}.` : `${upper(n)} is on${store}.`;
      }
      if (!done.length) return failed.length ? `Couldn't ${off ? "remove" : "add"} ${names(failed)}.` : unsure.length ? "That may not have gone through." : `Already on${store}.`;
      const what = done.length === total ? "" : done.length === 1 ? lower(done[0]!.label) + " " : `${done.length} things `;
      if (!off) return `Added ${what}to${store}.`;
      return what ? `Took ${what}off${store}.` : `Removed from${store}.`;
    }
    case "device": {
      const word = deviceWord(r.action);
      if (one) return one.state === "failed" ? `${one.label} didn't answer.` : one.state === "unsure" ? `${one.label} may not have changed.` : word !== "changed" ? `${one.label} is ${word}.` : levelOf(r, one) ? `${one.label}${r.action === "volume" ? " volume" : ""} is at ${levelOf(r, one)}.` : `${one.label} changed.`;
      if (failed.length) return `${num(failed.length)} ${things(r.rows, failed.length)} didn't answer.`;
      if (unsure.length) return `${num(unsure.length)} ${things(r.rows, unsure.length)} may not have changed.`;
      const level = levelOf(r, r.rows[0]!);
      if (level && r.rows.every((x) => levelOf(r, x) === level)) return `${total} ${things(r.rows, total)} at ${level}.`;
      return `${total} ${things(r.rows, total)} ${word}.`;
    }
    case "memory": {
      const forgot = r.action === "forgot";
      if (failed.length) return forgot ? "Couldn't forget that." : "Couldn't remember that.";
      if (unsure.length) return forgot ? "That may not be forgotten." : "That may not be saved.";
      const who = r.rows[0]?.scope === "household" ? "the household" : "only you";
      return forgot ? "Forgot that." : `Remembered, ${who}.`;
    }
    case "request": {
      const what = one ? "it" : "them";
      const asked = !r.action || r.action === "asked";
      if (failed.length === r.rows.length) return asked ? `Couldn't ask Avrana for ${what}.` : "That didn't change in Avrana.";
      if (unsure.length) return "Avrana may not have gotten that.";
      if (r.action === "cancelled") return one ? "Cancelled the request." : "Cancelled the requests.";
      if (r.action === "marked") return `Marked ${what} finished in Avrana.`;
      if (r.action === "unmarked") return `Marked ${what} not finished in Avrana.`;
      if (r.action === "listed") return `Put ${what} on ${r.title ? `your ${r.title} list` : "your list"} in Avrana.`;
      if (r.action === "unlisted") return `Took ${what} off ${r.title ? `your ${r.title} list` : "your list"} in Avrana.`;
      return r.action === "save" ? `Saved ${what} in Avrana.` : r.action === "unsave" ? `Took ${what} out of your saved.` : `Asked Avrana for ${what}.`;
    }
  }
  return "";
}

/** The one line left after a Yes to many things at once, when all of them did; "" when rows are needed. */
export function confirmedLine(r: Result): string {
  const n = r.rows.length + (r.more ?? 0);
  if (r.after || r.kind !== "device" || (r.action !== "on" && r.action !== "off") || n < 2 || !r.rows.every(fine)) return "";
  return `Turned ${r.action} all ${n} ${things(r.rows, n)}.`;
}

const WORD: Record<string, string> = { already: "Already on it", unsure: "Not sure", undone: "Undone", changed: "Changed since", have: "Have", low: "Low", out: "Out", unknown: "Not marked" };

/** What one row says at its right. */
export function stateWord(r: Result, x: ResultRow): string {
  const s = x.state ?? "done";
  if (s === "done") {
    if (r.kind === "list") return r.action === "remove" ? "Removed" : "Added";
    if (r.kind === "device") return levelOf(r, x) ? levelOf(r, x) : r.action === "on" ? "On" : r.action === "off" ? "Off" : "Done";
    if (r.kind === "memory") return r.action === "forgot" ? "Forgotten" : "Kept";
    if (r.kind === "request") return r.action === "asked" ? "Asked" : "Done";
    return "";
  }
  if (s === "failed") return r.kind === "device" ? "No answer" : r.kind === "list" ? (r.action === "remove" ? "Still on it" : "Not added") : "Didn't work";
  if (s === "undone") return r.kind === "device" ? "Back" : r.kind === "list" ? "Removed" : "Undone";
  return WORD[s] ?? s;
}

export interface ShownRows {
  rows: { row: ResultRow; word: string; warn: boolean }[];
  /** How many are folded away behind "N more". */
  more: number;
}

const SHOWN = 5;

/** The rows under the line. Say it once: one write needs none, and rows that all say the same say nothing. */
export function shownRows(r: Result, open = false): ShownRows {
  if (isWrite(r) && r.rows.length + (r.more ?? 0) <= 1) return { rows: [], more: 0 };
  if (r.kind === "stock" && r.rows.length <= 1) return { rows: [], more: 0 };
  const words = r.rows.map((x) => (r.kind === "dishes" || r.kind === "events" ? "" : stateWord(r, x)));
  const same = isWrite(r) && new Set(words).size === 1;
  const rows = r.rows.map((row, i) => ({ row, word: same ? "" : words[i]!, warn: row.state === "failed" || row.state === "unsure" }));
  const cut = open || rows.length <= SHOWN + 1 ? rows.length : SHOWN;
  return { rows: rows.slice(0, cut), more: rows.length - cut + (r.more ?? 0) };
}

export interface Action {
  label: string;
  /** Undo this block by its token, or say something. */
  undo?: string;
  send?: string;
}

/** The one thing a block offers, or null: actions go when they expire, the rows stay. */
export function actionOf(r: Result, now = Date.now()): Action | null {
  if (r.after && !r.after.kept) return null;
  // A light that didn't answer is asked again on its own: never the whole request.
  if (r.kind === "device" && (r.action === "on" || r.action === "off")) {
    const failed = r.rows.filter((x) => x.state === "failed");
    if (failed.length === 1 && !failed[0]!.sent) {
      const name = failed[0]!.label;
      const short = /lamp$/i.test(name) ? "the lamp" : /light$/i.test(name) ? "the light" : "";
      return { label: short && name.length > 14 ? `Try ${short} again` : name.length > 20 ? "Try that one again" : `Try ${name} again`, send: `turn ${r.action} ${name}` };
    }
  }
  const u = r.undo;
  if (!u || (u.expiresAt && Date.parse(u.expiresAt) <= now)) return null;
  const label = u.label || (r.kind === "device" ? (r.action === "off" ? "Turn back on" : r.action === "on" ? "Turn back off" : "Undo") : "Undo");
  return { label, undo: u.token };
}

/** A few words for the Earlier list: what came of an ask. */
export function summary(results: Result[]): string {
  return results.map((r) => outcomeLine(r) || (r.kind === "events" ? `${r.rows.length || "No"} ${r.rows.length === 1 ? "thing" : "things"} on the calendar` : r.rows.map((x) => x.label).slice(0, 3).join(", "))).filter(Boolean).join(" ").replace(/\.$/, "");
}
