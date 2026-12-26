// Gemmy's side of the chat: pairing, sending, streaming, stopping (Kern P2 item 8, A-6). No drawing here (chat.ts).
// People only ever read "Gemmy"; "kern" is the internal name in code, routes, headers and saved keys.
// The contract assumed here is written down in docs/kern-tab.md. In short:
//   * POST {origin}/v1/chat with this phone's device token (Authorization: Bearer),
//     asking for server-sent events and taking plain JSON when that's what comes back.
//   * A write the server holds for confirmation shows its question with Yes / No,
//     and the tap sends that exact token back. The model never sees the token.
//   * The kill switch (GET {origin}/v1/status, or a 503 "kill_switch") turns the tab off.
// Kitchen Brain never sees the device token: it stays on this phone.
import { api } from "./api";
import { exchanges, loadChats, newId, saveChats, titleOf, type Chat, type Choice, type Keep, type Msg, type Source } from "./chats";
import { readPairing, redeem } from "./kern-pair";
import { finishSignIn, readReturn, signInPage, startSignIn, type Back } from "./kern-signin";
import { plain, safeHref } from "./markdown";
import { changedSomething, clip, outcomeLine, readResults, type Result } from "./results";
import { setHouseholdZone } from "./receipt-lines";
import { SseParser } from "./sse";
import { state } from "./state";

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem("k2:" + key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

export const MAX_MESSAGE = 2000;
/** Nothing at all from the server for this long means the connection is gone. */
const SILENCE_MS = 90_000;
/** After this long with nothing said, the next message starts a new chat. */
export const QUIET_MS = 30 * 60_000;

const start = loadChats();

export const kern = {
  /** Where kern-core is (from Kitchen Brain's KERN_ORIGIN); null = not set up. */
  origin: load<string | null>("kernOrigin", null),
  /** This phone's device token, from pairing. The saved key keeps its old name, so a paired phone stays paired. */
  token: load<string>("kernToken", ""),
  /** Whose phone this is, once Gemmy has said: someone else signing in must not find these chats. "" = not known. */
  member: load<string>("kernMember", ""),
  /** Avrana's sign-in page, when Gemmy can be signed in to that way. */
  signIn: null as string | null,
  /** Gemmy turned this phone's token down: sign in again. The chats stay for the same person. */
  refused: false,
  /** Every chat kept on this phone, newest first. */
  chats: start.chats,
  /** The one on screen; "" = a new one, which is only kept once something is said. */
  open: start.open,
  /** Kill switch: null when on, else why it's off. */
  off: null as string | null,
  /** The server can look a turn up without running it, so "Check" is offered. */
  replay: false,
  /** This Gemmy can write down what's said to the phone, and can send it alerts. */
  listen: false,
  alerts: false,
  /** Bumped on every change, so render() knows to redraw. */
  rev: 0,
};

/** The chat on screen was picked from Earlier, so it goes on however long it was quiet. */
let picked = false;

/** Replies on their way, by chat: each chat waits for its own. */
const live = new Map<string, { abort: AbortController; reply: Msg; stopped: boolean }>();

export const chat = (): Chat | undefined => kern.chats.find((c) => c.id === kern.open);
export const messages = (): Msg[] => chat()?.messages ?? [];
export const replying = (): boolean => live.has(kern.open);
/** On only when Gemmy can take a message in this chat. */
export const canSend = (): boolean => !!kern.origin && !!kern.token && !kern.refused && !kern.off && state.online && !replying();

let redraw: () => void = () => {};
let paint: (msg: Msg) => void = () => {};
let say: (words: string) => void = () => {};
/** `change` redraws; `delta` is for words arriving in one reply; `spoken` is what a screen reader should hear. */
export function onKernChange(change: () => void, delta: (msg: Msg) => void = () => {}, spoken: (words: string) => void = () => {}): void {
  [redraw, paint, say] = [change, delta, spoken];
}

function changed(): void {
  kern.rev++;
  kern.chats = saveChats(kern.chats, kern.open, new Set([kern.open, ...live.keys()]));
  localStorage.setItem("k2:kernToken", JSON.stringify(kern.token));
  localStorage.setItem("k2:kernMember", JSON.stringify(kern.member));
  localStorage.setItem("k2:kernOrigin", JSON.stringify(kern.origin));
  redraw();
}

// ---- pairing ----------------------------------------------------------------

let pairing = false;

/** A code this page was opened with, and why it didn't pair (never saved). */
export const offered = { code: "", said: "" };

/** Pair with what was pasted or scanned. Returns null when paired, else what to tell the person. */
export async function pair(raw: string): Promise<string | null> {
  const read = readPairing(raw);
  if (/^klk_/.test(raw.trim())) return "That's a Gemmy link. Paste it under Avrana.";
  if (!read) return "That doesn't look like a pairing code.";
  if (!kern.origin) return "Gemmy isn't set up yet.";
  if (pairing) return "Pairing…"; // a code works once: a second tap must not spend it twice
  pairing = true;
  try {
    const got = await redeem(kern.origin, read);
    if ("said" in got) return got.said;
    adopt(got.token, got.member ?? "");
    return null;
  } finally {
    pairing = false;
  }
}

/** This phone's new token. Chats stay only when they are known to be the same person's. */
function adopt(token: string, member: string): void {
  if (kern.chats.length && (!member || member !== kern.member)) forgetChats();
  kern.token = token;
  kern.member = member;
  kern.off = null;
  kern.refused = false;
  offered.code = offered.said = "";
  changed();
  void checkStatus();
}

// ---- Sign in with Avrana ------------------------------------------------------

let back: Back | null = null;

/** Opened by Avrana after Allow: take the one-time code out of the address bar at once. True when that's what this was. */
export function signInFromAddress(): boolean {
  back = readReturn(location.hash);
  if (!back) return false;
  history.replaceState(null, "", location.pathname + location.search);
  return true;
}

/** Off to Avrana. Returns what to say when that can't start. */
export async function signIn(go: (url: string) => void = (url) => location.assign(url)): Promise<string | null> {
  if (!kern.signIn) return "Gemmy can't do that right now.";
  try {
    // A phone paired before this existed doesn't know whose it is. Asked now, its chats can stay.
    if (kern.token && !kern.member && !kern.refused) await learnMember();
    go(await startSignIn(kern.signIn));
    return null;
  } catch {
    return "Couldn't open Avrana. Try again.";
  }
}

async function learnMember(): Promise<void> {
  const token = kern.token;
  try {
    const res = await fetch(kern.origin + "/api/v1/me/settings", { headers: headers(false), cache: "no-store" });
    const body = (await res.json()) as { member?: unknown };
    if (res.ok && typeof body.member === "string" && token === kern.token) {
      kern.member = body.member;
      changed();
    }
  } catch {
    // unknown stays unknown
  }
}

/** Once Gemmy's address is known: finish what Allow started. True when this phone is now signed in. */
export async function completeSignIn(): Promise<boolean> {
  const got = back;
  back = null;
  if (!got) return false;
  const done = "said" in got ? got : kern.origin ? await finishSignIn(kern.origin, got, kern.token) : { said: "Couldn't reach Gemmy. Turn on Tailscale and try again." };
  if ("said" in done) {
    offered.said = done.said;
    changed();
    return false;
  }
  adopt(done.token, done.member);
  return true;
}

/** Ask where to sign in, when this phone needs to. */
export async function loadSignIn(): Promise<void> {
  if (!kern.origin || kern.signIn) return;
  const page = await signInPage(kern.origin);
  if (page !== kern.signIn) {
    kern.signIn = page;
    changed();
  }
}

/** Gemmy answered 401: say so where the person is, with the way back in. */
export function turnedDown(token: string): void {
  if (kern.refused || !token || token !== kern.token) return;
  kern.refused = true;
  changed();
}

/** The "Kern" days' copy of the conversation, kept for a web rollback until the person wants it gone. */
const dropOldCopy = (): void => ["k2:kernChat", "k2:kernConversation"].forEach((key) => localStorage.removeItem(key));

/** Forget this pairing and everything said under it: the next person to pair this phone must not find it. The phone's
 *  side is done at once, online or not. True when Gemmy also cancelled this phone's access (or already had). */
export async function unpair(): Promise<boolean> {
  const { origin, token, refused } = kern;
  forgetChats();
  kern.token = kern.member = "";
  kern.replay = kern.refused = false;
  changed();
  if (!origin || !token || refused) return true;
  try {
    const res = await fetch(origin + "/api/v1/devices/this", { method: "DELETE", headers: { authorization: "Bearer " + token }, cache: "no-store" });
    return res.ok || res.status === 401;
  } catch {
    return false;
  }
}

function forgetChats(): void {
  for (const id of [...live.keys()]) stop(id);
  kern.chats = [];
  kern.open = "";
  picked = false;
  dropOldCopy();
}

/** Safari on an iPhone, not the app on the Home Screen. The two don't share storage, so pairing one doesn't pair the other. */
export const inSafari = (): boolean => (navigator as { standalone?: boolean }).standalone === false;

/** Opened from a QR link with `#kern-pair=…`: keep the code in memory and take it out of the address bar. */
export function pairFromAddress(): void {
  const m = /^#kern-pair=(.+)$/.exec(location.hash);
  if (!m) return;
  offered.code = m[0];
  history.replaceState(null, "", location.pathname + location.search);
}

/** Once Gemmy's address is known: use that code, except in Safari, where the person picks which of the two gets it. */
export async function pairOffered(): Promise<void> {
  if (!offered.code || kern.token || inSafari()) return;
  offered.said = (await pair(offered.code)) ?? "";
  if (offered.said) changed();
}

// ---- the chats on this phone ----------------------------------------------------

export function newChat(): void {
  picked = false;
  kern.open = "";
  changed();
}

export function openChat(id: string): void {
  picked = true;
  kern.open = id;
  changed();
}

/** Take a chat off this phone. Returns how to put it back. */
export function deleteChat(id: string): () => void {
  stop(id);
  const gone = kern.chats.find((c) => c.id === id);
  const wasOpen = kern.open === id;
  kern.chats = kern.chats.filter((c) => c.id !== id);
  if (wasOpen) kern.open = "";
  changed();
  return () => {
    if (!gone || kern.chats.some((c) => c.id === id)) return;
    kern.chats = [...kern.chats, gone];
    if (wasOpen && !kern.open) kern.open = id;
    changed();
  };
}

/** After "forget our conversations": nothing of them stays on the phone either. */
export function clearChats(): void {
  for (const id of [...live.keys()]) stop(id);
  kern.chats = [];
  kern.open = "";
  dropOldCopy();
  changed();
}

// ---- talking to kern-core ---------------------------------------------------

/** Where kern-core is, from Kitchen Brain (it's also the only origin the CSP allows). */
export async function loadOrigin(): Promise<void> {
  try {
    const { origin, tz } = await api.kern();
    setHouseholdZone(tz);
    if (origin !== kern.origin) {
      kern.origin = origin;
      changed();
    }
  } catch {
    // keep the saved one
  }
}

function headers(json = true): Record<string, string> {
  return {
    Authorization: "Bearer " + kern.token,
    "X-Kern-Channel": "app",
    ...(json ? { "Content-Type": "application/json" } : {}),
  };
}

/** The kill switch, as kern-core reports it. Unknown (no route yet) counts as on. */
export async function checkStatus(): Promise<boolean> {
  if (!kern.origin || !kern.token || !state.online) return false;
  const token = kern.token;
  try {
    const res = await fetch(kern.origin + "/v1/status", { headers: headers(false), cache: "no-store" });
    if (res.status === 401) turnedDown(token);
    if (!res.ok) return false;
    if (!kern.member) void learnMember(); // while the token still works: later is too late to know whose chats these are
    const body = (await res.json()) as { enabled?: boolean; reason?: string; replayOnly?: boolean; listen?: boolean; alerts?: boolean };
    const off = body.enabled === false ? body.reason || "Switched off" : null;
    const replay = body.replayOnly === true;
    const [listen, alerts] = [body.listen === true, body.alerts === true];
    if (off !== kern.off || replay !== kern.replay || listen !== kern.listen || alerts !== kern.alerts) {
      kern.listen = listen;
      kern.alerts = alerts;
      kern.off = off;
      kern.replay = replay;
      changed();
    }
    return true;
  } catch {
    return false; // unreachable: the next message will say so
  }
}

interface ChatReply {
  /** `replayOnly` only: "unknown" = the server has no record of that turn. */
  turnState?: string;
  reply?: string;
  mode?: string;
  degraded?: string[];
  confirmation?: { token: string; question: string; expiresAt?: string; yes?: string; no?: string; confirmLabel?: string; declineLabel?: string } | null;
  sources?: unknown;
  choices?: unknown;
  offer?: { kind?: string } | null;
  results?: unknown;
  outcome?: unknown;
  changed?: unknown;
  remember?: unknown;
  detail?: string;
  code?: string;
}

const LOST = "Lost the connection.\nIt may still have gone through.";
const CANT_TELL = "That may not have gone through.";
const UNFINISHED = "Gemmy couldn't finish that.\nIt may still have gone through.";

/** Words for an answer that was a failure, and whether the server said no before running anything. */
function failure(status: number, body: ChatReply): { text: string; refused?: boolean } {
  if (status === 401) return { text: "This phone isn't signed in to Gemmy anymore.", refused: true };
  if (status === 403) return { text: "Gemmy won't take that from this phone.", refused: true };
  if (status === 429) return { text: "Too many messages at once. Wait a minute.", refused: true };
  if (body.code === "kill_switch") return { text: "Gemmy is switched off.", refused: true };
  if (/still running/.test(body.detail ?? "")) return { text: "Gemmy is still finishing that one." };
  return { text: UNFINISHED };
}

const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.filter((x) => x && typeof x === "object") : []) as Record<string, unknown>[];
const text = (v: unknown): string => (typeof v === "string" ? v.trim() : "");

/** The reply's sources, one of each. A web one with a link we wouldn't follow is left out. */
export function readSources(raw: unknown): Source[] {
  const out = new Map<string, Source>();
  for (const s of list(raw)) {
    const url = text(s.url) ? safeHref(text(s.url)) : null;
    if (s.kind === "web" || text(s.url)) {
      if (url && /^https?:/.test(url) && !out.has(url)) out.set(url, { kind: "web", title: clip(s.title) || new URL(url).hostname, url });
    } else {
      const title = clip(s.title) || clip(s.citation);
      const locator = clip(s.locator);
      if (title) out.set(title + "\n" + locator, { kind: "document", title, ...(locator ? { locator } : {}) });
    }
  }
  return [...out.values()].slice(0, 12);
}

export function readChoices(raw: unknown): Choice[] {
  return list(raw)
    .map((c) => {
      const label = clip(c.label);
      const detail = clip(c.detail);
      return { label, send: text(c.send) || label, ...(detail ? { detail } : {}) };
    })
    .filter((c) => c.label)
    .slice(0, 8);
}

export function readKeep(raw: unknown): Keep | undefined {
  const [k] = list([raw]);
  const said = text(k?.text);
  if (!said || !text(k?.kind)) return undefined;
  const [old] = list([k!.replaces]);
  return { text: said, kind: text(k!.kind), ...(text(old?.id) && text(old?.text) ? { replaces: { id: text(old!.id), text: text(old!.text) } } : {}) };
}

function finish(msg: Msg, body: ChatReply): void {
  msg.text = body.reply ?? msg.text;
  msg.mode = body.mode;
  msg.degraded = body.degraded;
  msg.status = "done";
  msg.doing = undefined;
  const sources = readSources(body.sources);
  if (sources.length) {
    msg.sources = sources;
    // The server ends a document answer with its citations in words; the names under the reply say the same.
    const said = "\n\nSource: " + [...new Set(list(body.sources).map((s) => text(s.citation)))].join("; ");
    if (msg.text.endsWith(said)) msg.text = msg.text.slice(0, -said.length);
  }
  const choices = readChoices(body.choices);
  if (choices.length) msg.choices = choices;
  if (body.offer?.kind === "use_api") msg.offer = true;
  const c = body.confirmation;
  if (c?.token && c.question) {
    const yes = clip(c.yes ?? c.confirmLabel, 40);
    const no = clip(c.no ?? c.declineLabel, 40);
    msg.confirm = { token: c.token, question: c.question, ...(c.expiresAt ? { expiresAt: c.expiresAt } : {}), ...(yes ? { yes } : {}), ...(no ? { no } : {}) };
  }
  const results = readResults(body.results);
  if (results.length) msg.results = results;
  if (typeof body.outcome === "string") msg.outcome = body.outcome;
  const keep = readKeep(body.remember);
  if (keep) msg.keep = keep;
  const changed = typeof body.changed === "boolean" ? body.changed : results.length ? results.some(changedSomething) : undefined;
  if (changed !== undefined) msg.changed = changed;
}

/** Say something in the open chat. A new one is made if none is, or if this one has been quiet for half an hour. */
export async function send(words: string, how: { answered?: Msg["answered"]; cont?: string } = {}): Promise<void> {
  const message = words.trim().slice(0, MAX_MESSAGE);
  if (!message || !canSend()) return;
  const { answered, cont } = how;
  let to = chat();
  const quiet = !!to && !picked && !cont && !answered && Date.now() - to.at > QUIET_MS;
  if (!to || quiet) {
    to = { id: newId(), title: titleOf(message), at: Date.now(), messages: [], ...(quiet ? { after: to!.id } : {}) };
    kern.chats.unshift(to);
    kern.open = to.id;
  }
  // A held write lasts one turn: anything else said lets it lapse.
  for (const m of to.messages) if (m.confirm && !m.confirm.answer) m.confirm.answer = m.confirm.token === answered?.token ? answered.answer : "expired";
  const mine: Msg = { id: newId(), who: "me", text: message, at: Date.now(), turnId: newId(), ...(answered ? { answered } : {}), ...(cont ? { cont } : {}) };
  to.messages.push(mine);
  await ask(to, mine);
}

/** The exchange a reply sits in. */
const exchangeOf = (msg: Msg): string | undefined => exchanges(messages()).find((e) => e.reply?.id === msg.id || e.conts.some((t) => t.reply?.id === msg.id))?.mine.id;

/** Yes or No to a held write: the server's own token goes back with it. */
export function answer(msg: Msg, said: "yes" | "no"): Promise<void> {
  if (!msg.confirm || msg.confirm.answer || !canSend()) return Promise.resolve();
  if (msg.confirm.expiresAt && Date.parse(msg.confirm.expiresAt) <= Date.now()) return Promise.resolve();
  return send(said === "yes" ? "Yes" : "No", { answered: { token: msg.confirm.token, answer: said }, cont: exchangeOf(msg) });
}

/** How long kern-core holds what it offered. */
const OFFER_MS = 10 * 60_000;

/**
 * The one question still open: the newest one asked in any chat. Kern holds a single offer per member, so "the second
 * one" tapped under an older question would answer the newer one.
 */
export function openQuestion(): Msg | undefined {
  let newest: Msg | undefined;
  for (const c of [...kern.chats].reverse()) {
    for (const m of c.messages) if (m.who === "kern" && (m.choices?.length || m.confirm || m.outcome === "asked") && (!newest || m.at >= newest.at)) newest = m;
  }
  return newest?.at && Date.now() - newest.at > OFFER_MS ? undefined : newest;
}

/** Tap one of "which one?": what it sends goes under the same ask. */
export function choose(msg: Msg, choice: Choice): Promise<void> {
  if (msg.chosen || !canSend() || openQuestion() !== msg) return Promise.resolve();
  msg.chosen = choice;
  return send(choice.send, { cont: exchangeOf(msg) });
}

/** Cross a numbered step off, or back on. */
export function crossStep(msg: Msg, n: number): void {
  const done = new Set(msg.done ?? []);
  if (!done.delete(n)) done.add(n);
  msg.done = [...done].sort((a, b) => a - b);
  changed();
}

/** A follow-up offered on a row ("Add carrots"): said as the person's own, once. */
export function follow(msg: Msg, block: number, words: string): Promise<void> {
  if (!canSend()) return Promise.resolve();
  for (const row of msg.results?.[block]?.rows ?? []) if (row.send === words || row.state === "failed") row.sent = true;
  return send(words);
}

const keeping = new Set<string>();
/** "Want me to remember that?" Yes keeps the person's own words; no keeps nothing. */
export async function keepIt(msg: Msg, yes: boolean): Promise<void> {
  const k = msg.keep;
  if (!k || k.answer || keeping.has(msg.id)) return;
  delete k.failed;
  if (!yes) k.answer = "no";
  else {
    if (!kern.origin || !kern.token) return;
    keeping.add(msg.id);
    const body = JSON.stringify({ text: k.text, kind: k.kind, ...(k.replaces ? { replaces: k.replaces.id } : {}) });
    const ok = await fetch(kern.origin + "/api/v1/me/keep", { method: "POST", headers: headers(), body, cache: "no-store", signal: AbortSignal.timeout(12_000) }).then((r) => r.ok, () => false);
    keeping.delete(msg.id);
    if (ok) k.answer = "yes";
    else k.failed = true;
    say(ok ? "Gemmy will remember that." : "Couldn't save that.");
  }
  changed();
}

const undoing = new Set<string>();
export const isUndoing = (token: string): boolean => undoing.has(token);

/** Take a change back by its token. The server answers the same token the same way, so asking twice is safe. */
export async function undo(msg: Msg, block: number): Promise<void> {
  const r = msg.results?.[block];
  const token = r?.undo?.token;
  if (!r || !token || undoing.has(token) || !kern.origin || !kern.token) return;
  undoing.add(token);
  changed();
  try {
    const res = await fetch(kern.origin + "/api/v1/undo", { method: "POST", headers: headers(), body: JSON.stringify({ token }), cache: "no-store", signal: AbortSignal.timeout(20_000) });
    if (res.ok) settleUndo(r, (await res.json()) as ChatReply);
    else if (res.status === 409) r.after = { line: "Still undoing that.", kept: true };
    else if (res.status === 404 || res.status === 410) r.after = { line: "Couldn't undo that." };
    else r.after = { line: res.status === 503 ? "Gemmy is switched off. Not undone." : "Couldn't undo that. Try again.", kept: true };
  } catch {
    r.after = { line: "Lost the connection. It may not be undone.", kept: true };
  } finally {
    undoing.delete(token);
    changed();
    if (r.after) say(r.after.line);
  }
}

/** The server's words and the rows' new states replace what was there; the button goes. */
function settleUndo(r: Result, body: ChatReply): void {
  const after = readResults(body.results).flatMap((x) => x.rows);
  for (const row of r.rows) {
    const now = after.find((x) => x.label === row.label);
    if (now?.state) row.state = now.state;
  }
  const bad = after.some((x) => x.state === "failed" || x.state === "unsure" || x.state === "changed");
  r.after = { line: clip(body.reply, 200) || (bad ? "Couldn't undo all of it." : "Undone.") };
  delete r.undo;
}

/**
 * May this be asked again? One that never got a whole answer may: it keeps its id, so the server does nothing twice.
 * A finished one only when the server said it changed nothing.
 */
export function canRetry(mine: Msg, reply?: Msg): boolean {
  if (!reply || reply.status !== "done") return true;
  if (mine.answered) return false;
  return reply.changed === false && !reply.chosen;
}

/**
 * An answer ("the second one") to a "which one?" that is no longer the open one: Kern would read it against the newer
 * list, so it is never sent again. "Check" may still look.
 */
function answersOld(mine: Msg): boolean {
  const of = kern.chats.find((c) => c.messages.includes(mine))?.messages ?? [];
  const asked = of.slice(0, of.indexOf(mine)).findLast((m) => m.who === "kern" && m.choices?.some((c) => c.send === mine.text));
  return !!asked && openQuestion() !== asked;
}

/** The button under an ask that got no answer, and what it does. None = only the sentence: nothing safe to offer. */
export function failedButton(mine: Msg, reply?: Msg): "Try again" | "Send again" | "Check" | null {
  // Refused = the server said no before running anything.
  if (reply?.refused || reply?.unknown) return answersOld(mine) ? null : reply.refused ? "Try again" : "Send again";
  return kern.replay && mine.turnId ? "Check" : null;
}

const checking = new Set<string>();

/** "Check": look, and never do. The server is asked first whether it still knows how to only look. */
export async function check(mine: Msg): Promise<void> {
  const to = chat();
  if (!to || !canSend() || !mine.turnId || checking.has(mine.id)) return;
  checking.add(mine.id);
  try {
    const looked = await checkStatus();
    const at = to.messages.indexOf(mine);
    const reply = to.messages[at + 1]?.who === "kern" ? to.messages[at + 1] : undefined;
    if (at < 0 || reply?.status === "done") return;
    if (!looked) return say("Couldn't reach Gemmy. Try again.");
    if (!kern.replay || !canSend()) return;
    if (reply) to.messages.splice(at + 1, 1);
    await ask(to, mine, false, true);
  } finally {
    checking.delete(mine.id);
  }
}

/** Ask a message again, in its place. This runs it: every button that calls this says so. */
export async function retry(mine: Msg, useApi = false): Promise<void> {
  const to = chat();
  if (!to || !canSend()) return;
  const at = to.messages.indexOf(mine);
  if (at < 0 || answersOld(mine)) return;
  const reply = to.messages[at + 1]?.who === "kern" ? to.messages[at + 1] : undefined;
  if (!useApi && !canRetry(mine, reply)) return;
  if (!mine.turnId || (!useApi && reply?.status === "done")) mine.turnId = newId();
  if (reply) to.messages.splice(at + 1, 1);
  await ask(to, mine, useApi);
}

/** Say an ask differently. The old one only makes way when it's known to have changed nothing: the log mustn't lie. */
export async function resend(mine: Msg, words: string): Promise<void> {
  const to = chat();
  if (!to || !words.trim() || !canSend()) return;
  const e = exchanges(to.messages).find((x) => x.mine.id === mine.id);
  const harmless = !!e && !e.conts.length && (e.reply?.refused || (e.reply?.status === "done" && e.reply.changed === false));
  if (e && harmless) to.messages = to.messages.filter((m) => m !== e.mine && m !== e.reply);
  else if (e && words.trim() === mine.text && e.reply?.status !== "done") return retry(mine);
  await send(words);
}

/** Stop waiting for a chat's reply. The server isn't told: what it had already started may still finish. */
export function stop(id = kern.open): void {
  const on = live.get(id);
  if (!on) return;
  on.stopped = true;
  on.abort.abort();
}

async function ask(to: Chat, mine: Msg, useApi = false, replayOnly = false): Promise<void> {
  // A looked-up answer is as old as its ask: an old "which one?" fetched now must not become the open one.
  const reply: Msg = { id: newId(), who: "kern", text: "", at: replayOnly ? mine.at : Date.now(), status: "waiting" };
  const abort = new AbortController();
  const on = { abort, reply, stopped: false };
  live.set(to.id, on);
  to.messages.splice(to.messages.indexOf(mine) + 1, 0, reply);
  to.at = Date.now();
  changed();
  say("Gemmy is working on it");

  const body = {
    message: mine.text,
    turnId: mine.turnId,
    conversationId: to.id,
    stream: true,
    ...(mine.answered ? { confirmation: mine.answered } : {}),
    ...(useApi ? { useApi: true } : {}),
    ...(replayOnly ? { replayOnly: true } : {}),
  };
  let timer = 0;
  const heard = (): void => {
    clearTimeout(timer);
    timer = setTimeout(() => abort.abort(), SILENCE_MS) as unknown as number;
  };
  heard();
  const token = kern.token;
  try {
    const res = await fetch(kern.origin + "/v1/chat", {
      method: "POST",
      headers: { ...headers(), Accept: "text/event-stream, application/json" },
      body: JSON.stringify(body),
      signal: abort.signal,
      cache: "no-store",
    });
    if (!res.ok) {
      const said = (await res.json().catch(() => ({}))) as ChatReply;
      if (res.status === 503 && said.code === "kill_switch") kern.off = said.detail || "Switched off";
      if (res.status === 401) turnedDown(token);
      reply.status = "error";
      Object.assign(reply, failure(res.status, said));
      if (replayOnly) delete reply.refused; // a refused look says nothing about the send: no button that runs it
    } else if (!(res.headers.get("content-type") ?? "").includes("text/event-stream") || !res.body) {
      const said = (await res.json()) as ChatReply; // the non-streaming fallback
      if (on.stopped) return;
      if (replayOnly && said.turnState === "unknown") Object.assign(reply, { status: "error", text: CANT_TELL, unknown: true });
      else finish(reply, said);
    } else await stream(res.body, reply, abort.signal, heard);
  } catch {
    if (!on.stopped) {
      reply.status = reply.text ? "cut" : "error";
      reply.text ||= LOST;
    }
  } finally {
    clearTimeout(timer);
    if (on.stopped) reply.status = "stopped";
    reply.doing = undefined;
    live.delete(to.id);
    changed();
    if (kern.open === to.id) say(on.stopped ? "Stopped. It may still finish." : "Gemmy: " + heardWords(reply));
  }
}

async function stream(body: ReadableStream<Uint8Array>, reply: Msg, signal: AbortSignal, heard: () => void): Promise<void> {
  const reader = body.getReader();
  const words = new TextDecoder();
  const sse = new SseParser();
  const handle = (events: ReturnType<SseParser["push"]>): boolean => {
    for (const ev of events) {
      let data: Record<string, unknown> = {};
      try {
        data = JSON.parse(ev.data) as Record<string, unknown>;
      } catch {
        data = { text: ev.data };
      }
      if (ev.event === "delta" || ev.event === "message") {
        reply.text += typeof data.text === "string" ? data.text : "";
        reply.status = "streaming";
        reply.doing = undefined;
        paint(reply);
      } else if (ev.event === "status") {
        reply.doing = text(data.label) || undefined;
        paint(reply);
      } else if (ev.event === "done") {
        finish(reply, data as ChatReply);
        return true;
      } else if (ev.event === "error") {
        if (data.code === "kill_switch") kern.off = (data.detail as string) || "Switched off";
        const why = failure(503, data as ChatReply);
        reply.status = "error";
        reply.text = (reply.text ? reply.text + "\n\n" : "") + why.text;
        reply.refused = why.refused;
        return true;
      }
    }
    return false;
  };
  for (;;) {
    const { done, value } = await reader.read();
    if (signal.aborted) throw new DOMException("stopped", "AbortError");
    if (done) break;
    heard();
    if (handle(sse.push(words.decode(value, { stream: true })))) return void reader.cancel().catch(() => {});
  }
  if (handle(sse.end())) return;
  // Ended with no "done": keep what came, and say it stopped short.
  reply.status = reply.text ? "cut" : "error";
  reply.text ||= LOST;
}

/** What a screen reader hears when a reply lands: the outcome or the answer, and any question. */
function heardWords(reply: Msg): string {
  const said = reply.results?.map(outcomeLine).filter(Boolean).join(" ");
  return [said || plain(reply.text), reply.confirm?.question].filter(Boolean).join(" ");
}
