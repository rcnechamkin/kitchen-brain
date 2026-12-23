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
import { loadChats, newId, saveChats, titleOf, type Chat, type Choice, type Msg, type Source } from "./chats";
import { readPairing, redeem } from "./kern-pair";
import { plain, safeHref } from "./markdown";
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

const start = loadChats();

export const kern = {
  /** Where kern-core is (from Kitchen Brain's KERN_ORIGIN); null = not set up. */
  origin: load<string | null>("kernOrigin", null),
  /** This phone's device token, from pairing. The saved key keeps its old name, so a paired phone stays paired. */
  token: load<string>("kernToken", ""),
  /** Every chat kept on this phone, newest first. */
  chats: start.chats,
  /** The one on screen; "" = a new one, which is only kept once something is said. */
  open: start.open,
  /** Kill switch: null when on, else why it's off. */
  off: null as string | null,
  /** Bumped on every change, so render() knows to redraw. */
  rev: 0,
};

/** Replies on their way, by chat: each chat waits for its own. */
const live = new Map<string, { abort: AbortController; reply: Msg; stopped: boolean }>();

export const chat = (): Chat | undefined => kern.chats.find((c) => c.id === kern.open);
export const messages = (): Msg[] => chat()?.messages ?? [];
export const replying = (): boolean => live.has(kern.open);
/** On only when Gemmy can take a message in this chat. */
export const canSend = (): boolean => !!kern.origin && !!kern.token && !kern.off && state.online && !replying();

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
  if (!read) return "That doesn't look like a pairing code.";
  if (!kern.origin) return "Gemmy isn't set up on this Kitchen Brain.";
  if (pairing) return "Pairing…"; // a code works once: a second tap must not spend it twice
  pairing = true;
  try {
    const got = await redeem(kern.origin, read);
    if ("said" in got) return got.said;
    kern.token = got.token;
    kern.off = null;
    offered.code = offered.said = "";
    changed();
    void checkStatus();
    return null;
  } finally {
    pairing = false;
  }
}

export function unpair(): void {
  for (const id of [...live.keys()]) stop(id);
  kern.token = "";
  changed();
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
  kern.open = "";
  changed();
}

export function openChat(id: string): void {
  kern.open = id;
  changed();
}

export function renameChat(id: string, name: string): void {
  const c = kern.chats.find((x) => x.id === id);
  const title = name.trim().replace(/\s+/g, " ").slice(0, 60);
  if (!c || !title) return;
  Object.assign(c, { title, named: true });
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
export async function checkStatus(): Promise<void> {
  if (!kern.origin || !kern.token || !state.online) return;
  try {
    const res = await fetch(kern.origin + "/v1/status", { headers: headers(false), cache: "no-store" });
    if (!res.ok) return;
    const body = (await res.json()) as { enabled?: boolean; reason?: string };
    const off = body.enabled === false ? body.reason || "Switched off" : null;
    if (off !== kern.off) {
      kern.off = off;
      changed();
    }
  } catch {
    // unreachable: the next message will say so
  }
}

interface ChatReply {
  reply?: string;
  mode?: string;
  degraded?: string[];
  confirmation?: { token: string; question: string; expiresAt?: string } | null;
  sources?: unknown;
  choices?: unknown;
  offer?: { kind?: string } | null;
  detail?: string;
  code?: string;
}

/** Words for a failure, in the app's voice. */
function failure(status: number, body: ChatReply): string {
  if (status === 401) return "This phone's pairing isn't accepted anymore. Pair it again in Settings.";
  if (status === 403) return "Gemmy won't take that from this phone.";
  if (status === 429) return "That's a lot of messages. Try again in a minute.";
  if (body.code === "kill_switch") return "Gemmy is switched off.";
  if (/still running/.test(body.detail ?? "")) return "Gemmy is still finishing that one. Try again in a moment.";
  return "Gemmy couldn't answer just now.";
}

const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.filter((x) => x && typeof x === "object") : []) as Record<string, unknown>[];
const text = (v: unknown): string => (typeof v === "string" ? v.trim() : "");

/** The reply's sources, one of each. A web one with a link we wouldn't follow is left out. */
export function readSources(raw: unknown): Source[] {
  const out = new Map<string, Source>();
  for (const s of list(raw)) {
    const url = text(s.url) ? safeHref(text(s.url)) : null;
    if (s.kind === "web" || text(s.url)) {
      if (url && /^https?:/.test(url) && !out.has(url)) out.set(url, { kind: "web", title: text(s.title) || new URL(url).hostname, url });
    } else {
      const title = text(s.title) || text(s.citation);
      const locator = text(s.locator);
      if (title) out.set(title + "\n" + locator, { kind: "document", title, ...(locator ? { locator } : {}) });
    }
  }
  return [...out.values()].slice(0, 12);
}

export function readChoices(raw: unknown): Choice[] {
  return list(raw).map((c) => ({ label: text(c.label), send: text(c.send) || text(c.label) })).filter((c) => c.label).slice(0, 8);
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
  if (body.confirmation?.token && body.confirmation.question) msg.confirm = { ...body.confirmation };
}

/** Say something in the open chat (a new one is made if none is). */
export async function send(words: string, answered?: Msg["answered"]): Promise<void> {
  const message = words.trim().slice(0, MAX_MESSAGE);
  if (!message || !canSend()) return;
  let to = chat();
  if (!to) {
    to = { id: newId(), title: titleOf(message), at: Date.now(), messages: [] };
    kern.chats.unshift(to);
    kern.open = to.id;
  }
  // A held write lasts one turn: anything else said lets it lapse.
  for (const m of to.messages) if (m.confirm && !m.confirm.answer) m.confirm.answer = m.confirm.token === answered?.token ? answered.answer : "expired";
  const mine: Msg = { id: newId(), who: "me", text: message, at: Date.now(), turnId: newId(), ...(answered ? { answered } : {}) };
  to.messages.push(mine);
  await ask(to, mine);
}

/** Yes or No to a held write: the server's own token goes back with it. */
export function answer(msg: Msg, said: "yes" | "no"): Promise<void> {
  if (!msg.confirm || msg.confirm.answer) return Promise.resolve();
  return send(said === "yes" ? "Yes" : "No", { token: msg.confirm.token, answer: said });
}

/** The last exchange: what was said, and the reply to it if there is one. */
export function last(): { mine: Msg; reply?: Msg } | null {
  const all = messages();
  const at = all.findLastIndex((m) => m.who === "me");
  return at < 0 ? null : { mine: all[at]!, reply: all[at + 1] };
}

/** A finished reply can be asked for afresh; a Yes that was carried out can't be said twice. */
export const canRetry = (): boolean => {
  const l = last();
  return !!l && !(l.mine.answered && l.reply?.status === "done");
};

/** Ask the last message again. One that never got a whole answer keeps its id, so nothing it did is done twice. */
export async function retry(useApi = false): Promise<void> {
  const to = chat();
  const l = last();
  if (!to || !l || !canSend() || (!useApi && !canRetry())) return;
  if (!l.mine.turnId || (!useApi && l.reply?.status === "done")) l.mine.turnId = newId();
  to.messages = to.messages.slice(0, to.messages.indexOf(l.mine) + 1);
  await ask(to, l.mine, useApi);
}

/** Say the last message differently: it and its reply make way. */
export async function resend(words: string): Promise<void> {
  const to = chat();
  const l = last();
  if (!to || !l || !words.trim() || !canSend()) return;
  if (words.trim() === l.mine.text && l.reply?.status !== "done") return retry();
  to.messages = to.messages.slice(0, to.messages.indexOf(l.mine));
  if (!to.messages.length && !to.named) to.title = titleOf(words);
  await send(words);
}

/** Stop waiting for a chat's reply. The server isn't told: what it had already started may still finish. */
export function stop(id = kern.open): void {
  const on = live.get(id);
  if (!on) return;
  on.stopped = true;
  on.abort.abort();
}

async function ask(to: Chat, mine: Msg, useApi = false): Promise<void> {
  const reply: Msg = { id: newId(), who: "kern", text: "", at: Date.now(), status: "waiting" };
  const abort = new AbortController();
  const on = { abort, reply, stopped: false };
  live.set(to.id, on);
  to.messages.push(reply);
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
  };
  let timer = 0;
  const heard = (): void => {
    clearTimeout(timer);
    timer = setTimeout(() => abort.abort(), SILENCE_MS) as unknown as number;
  };
  heard();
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
      reply.status = "error";
      reply.text = failure(res.status, said);
    } else if (!(res.headers.get("content-type") ?? "").includes("text/event-stream") || !res.body) {
      const said = (await res.json()) as ChatReply; // the non-streaming fallback
      if (!on.stopped) finish(reply, said);
    } else await stream(res.body, reply, abort.signal, heard);
  } catch {
    if (!on.stopped) {
      reply.status = reply.text ? "cut" : "error";
      reply.text ||= "Couldn't reach Gemmy.";
    }
  } finally {
    clearTimeout(timer);
    if (on.stopped) reply.status = "stopped";
    reply.doing = undefined;
    live.delete(to.id);
    changed();
    if (kern.open === to.id) say(on.stopped ? "Stopped" : "Gemmy: " + plain(reply.text));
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
        reply.text = (reply.text ? reply.text + "\n\n" : "") + why;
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
  reply.text ||= "Gemmy didn't answer.";
}

/** "Remember this": the words go in the box, for the person to send as their own. */
export function rememberDraft(msg: Msg): string {
  const words = msg.who === "kern" ? plain(msg.text) : msg.text;
  return ("Remember that " + words.replace(/^remember (that )?/i, "")).slice(0, MAX_MESSAGE);
}
