// The Kern tab: chat with kern-core from the kitchen app (Kern P2 item 8, A-6).
// The contract assumed here is written down in docs/kern-tab.md. In short:
//   * POST {origin}/v1/chat with this phone's device token (Authorization: Bearer),
//     asking for server-sent events and taking plain JSON when that's what comes back.
//   * Kern's words are drawn by markdown.ts as text: no HTML, no images, safe links.
//   * A write the server holds for confirmation shows its question with Yes / No,
//     and the tap sends that exact token back. The model never sees the token.
//   * The kill switch (GET {origin}/v1/status, or a 503 "kill_switch") turns the tab off.
// Kitchen Brain never sees the device token: it stays on this phone.
import { api } from "./api";
import { setHouseholdZone } from "./receipt-lines";
import { button, el } from "./dom";
import { plain, render as markdown } from "./markdown";
import { degradedNote } from "./kern-note";
import { readPairing, redeem } from "./kern-pair";
import { moreButton } from "./menu";
import { empty, lead } from "./render";
import { SseParser } from "./sse";
import { state } from "./state";

export interface Confirmation {
  token: string;
  /** Written by the server from the held call's arguments, never by the model. */
  question: string;
  expiresAt?: string;
  answer?: "yes" | "no" | "expired";
}

export interface Msg {
  id: string;
  who: "me" | "kern";
  text: string;
  at: number;
  /** Kern only: still arriving, finished, or failed (the text says why). */
  status?: "waiting" | "streaming" | "done" | "error";
  mode?: string;
  degraded?: string[];
  confirm?: Confirmation;
  /** What it's doing right now, from a `status` event ("Checking the list"). */
  doing?: string;
}

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem("k2:" + key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

const MAX_KEPT = 60;
const HISTORY_TURNS = 6;
const MAX_MESSAGE = 2000;

export const kern = {
  /** Where kern-core is (from Kitchen Brain's KERN_ORIGIN); null = not set up. */
  origin: load<string | null>("kernOrigin", null),
  /** This phone's device token, from pairing. */
  token: load<string>("kernToken", ""),
  conversation: load<string>("kernConversation", ""),
  messages: load<Msg[]>("kernChat", []),
  /** Kill switch: null when on, else why it's off. */
  off: null as string | null,
  busy: false,
  /** Bumped on every change, so render() knows to redraw. */
  rev: 0,
};

let redraw: () => void = () => {};
export function onKernChange(fn: () => void): void {
  redraw = fn;
}

function changed(): void {
  kern.rev++;
  kern.messages = kern.messages.slice(-MAX_KEPT);
  // Nothing half-finished is kept: a reload shouldn't show a reply as still coming.
  const kept = kern.messages.filter((m) => m.status !== "waiting" && m.status !== "streaming");
  localStorage.setItem("k2:kernChat", JSON.stringify(kept));
  localStorage.setItem("k2:kernToken", JSON.stringify(kern.token));
  localStorage.setItem("k2:kernOrigin", JSON.stringify(kern.origin));
  localStorage.setItem("k2:kernConversation", JSON.stringify(kern.conversation));
  redraw();
}

/** A random id that works without HTTPS (crypto.randomUUID needs a secure page). */
function newId(): string {
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

// ---- pairing ----------------------------------------------------------------

let pairing = false;

/** Pair with what was pasted or scanned. Returns null when paired, else what to tell the person. */
export async function pair(raw: string): Promise<string | null> {
  const read = readPairing(raw);
  if (!read) return "That doesn't look like a pairing code.";
  if (!kern.origin) return "Kern isn't set up on this Kitchen Brain.";
  if (pairing) return "Pairing…"; // a code works once: a second tap must not spend it twice
  pairing = true;
  try {
    const got = await redeem(kern.origin, read);
    if ("said" in got) return got.said;
    kern.token = got.token;
    kern.off = null;
    offered = "";
    pairSaid = "";
    changed();
    void checkStatus();
    return null;
  } finally {
    pairing = false;
  }
}

export function unpair(): void {
  kern.token = "";
  changed();
}

/** A code this page was opened with, and why it didn't pair (never saved). */
let offered = "";
let pairSaid = "";

/** Safari on an iPhone, not the app on the Home Screen. The two don't share storage, so pairing one doesn't pair the other. */
const inSafari = (): boolean => (navigator as { standalone?: boolean }).standalone === false;

/** Opened from a QR link with `#kern-pair=…`: keep the code in memory and take it out of the address bar. */
export function pairFromAddress(): void {
  const m = /^#kern-pair=(.+)$/.exec(location.hash);
  if (!m) return;
  offered = m[0];
  history.replaceState(null, "", location.pathname + location.search);
}

/** Once Kern's address is known: use that code, except in Safari, where the person picks which of the two gets it. */
export async function pairOffered(): Promise<void> {
  if (!offered || kern.token || inSafari()) return;
  pairSaid = (await pair(offered)) ?? "";
  if (pairSaid) changed();
}

export function clearConversation(): void {
  kern.messages = [];
  kern.conversation = "";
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
    const off = body.enabled === false ? body.reason || "Switched off." : null;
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
  detail?: string;
  code?: string;
}

/** The last few finished turns, oldest first, as kern-core's `history`. */
function pastTurns(): { role: "user" | "assistant"; content: string }[] {
  return kern.messages
    .filter((m) => m.who === "me" || m.status === "done")
    .slice(-HISTORY_TURNS * 2)
    .map((m) => ({ role: m.who === "me" ? "user" : "assistant", content: m.text }));
}

/** Words for a failure, in the app's voice. */
function failure(status: number, body: ChatReply): string {
  if (status === 401) return "This phone's Kern pairing isn't accepted. Pair it again in Settings.";
  if (status === 403) return "Kern won't take that from this phone.";
  if (status === 429) return "That's a lot of messages. Try again in a minute.";
  if (status === 503 && body.code === "kill_switch") return "Kern is switched off.";
  return "Kern couldn't answer just now.";
}

function finish(msg: Msg, body: ChatReply): void {
  msg.text = body.reply ?? msg.text;
  msg.mode = body.mode;
  msg.degraded = body.degraded;
  msg.status = "done";
  msg.doing = undefined;
  if (body.confirmation?.token && body.confirmation.question) msg.confirm = { ...body.confirmation };
}

/** Send one message (or a Yes / No to a held write) and show the reply as it arrives. */
export async function send(text: string, confirm?: { msg: Msg; answer: "yes" | "no" }): Promise<void> {
  const message = text.trim().slice(0, MAX_MESSAGE);
  if (!message || kern.busy || !kern.origin || !kern.token || kern.off) return;
  kern.busy = true;
  const past = pastTurns();
  // A held write lasts one turn: anything else said lets it lapse.
  for (const m of kern.messages) if (m.confirm && !m.confirm.answer && m !== confirm?.msg) m.confirm.answer = "expired";
  if (confirm?.msg.confirm) confirm.msg.confirm.answer = confirm.answer;
  kern.conversation ||= newId();
  kern.messages.push({ id: newId(), who: "me", text: message, at: Date.now() });
  const reply: Msg = { id: newId(), who: "kern", text: "", at: Date.now(), status: "waiting" };
  kern.messages.push(reply);
  changed();

  const body = {
    message,
    turnId: newId(),
    conversationId: kern.conversation,
    history: past,
    stream: true,
    ...(confirm?.msg.confirm ? { confirmation: { token: confirm.msg.confirm.token, answer: confirm.answer } } : {}),
  };
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 90_000);
  try {
    const res = await fetch(kern.origin + "/v1/chat", {
      method: "POST",
      headers: { ...headers(), Accept: "text/event-stream, application/json" },
      body: JSON.stringify(body),
      signal: stop.signal,
      cache: "no-store",
    });
    if (!res.ok) {
      const said = (await res.json().catch(() => ({}))) as ChatReply;
      if (res.status === 503 && said.code === "kill_switch") kern.off = said.detail || "Switched off.";
      reply.status = "error";
      reply.text = failure(res.status, said);
      return;
    }
    if (!(res.headers.get("content-type") ?? "").includes("text/event-stream") || !res.body) {
      finish(reply, (await res.json()) as ChatReply); // the non-streaming fallback
      return;
    }
    await stream(res.body, reply);
  } catch {
    reply.status = "error";
    reply.text = reply.text ? reply.text + "\n\n*That got cut off.*" : "Couldn't reach Kern.";
  } finally {
    clearTimeout(timer);
    kern.busy = false;
    changed();
  }
}

async function stream(body: ReadableStream<Uint8Array>, reply: Msg): Promise<void> {
  const reader = body.getReader();
  const text = new TextDecoder();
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
        reply.doing = typeof data.label === "string" ? data.label : undefined;
        paint(reply);
      } else if (ev.event === "done") {
        finish(reply, data as ChatReply);
        return true;
      } else if (ev.event === "error") {
        if (data.code === "kill_switch") kern.off = (data.detail as string) || "Switched off.";
        reply.status = "error";
        reply.text = (reply.text ? reply.text + "\n\n" : "") + failure(503, data as ChatReply);
        return true;
      }
    }
    return false;
  };
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (handle(sse.push(text.decode(value, { stream: true })))) return void reader.cancel().catch(() => {});
  }
  if (handle(sse.end())) return;
  // Ended with no "done": keep what came, and say it stopped.
  reply.status = reply.text ? "done" : "error";
  if (!reply.text) reply.text = "Kern didn't answer.";
}

// ---- drawing ----------------------------------------------------------------

const drawn = new Map<string, HTMLElement>();

/** Redraw one reply in place while it streams (no full redraw per word). */
function paint(msg: Msg): void {
  const node = drawn.get(msg.id);
  if (node?.isConnected) node.replaceWith(message(msg));
  else redraw();
}

const time = (at: number): string => new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

/** "Remember this": the words go in the box, for the person to send as their own. */
export function rememberDraft(msg: Msg): string {
  const words = msg.who === "kern" ? plain(msg.text) : msg.text;
  return ("Remember that " + words.replace(/^remember (that )?/i, "")).slice(0, MAX_MESSAGE);
}

let fillBox: (text: string) => void = () => {};
export function onFill(fn: (text: string) => void): void {
  fillBox = fn;
}

function message(msg: Msg): HTMLElement {
  const said = el("div", { className: "said" });
  if (msg.who === "me") said.textContent = msg.text;
  else if (msg.status === "waiting" && !msg.text) {
    // Skeleton lines (they show only after 250 ms, like the lists' first load).
    for (const w of [72, 88, 54]) {
      const bar = el("i", { className: "skel-line" });
      bar.style.width = w + "%"; // CSSOM, not a style attribute: the CSP allows it
      said.append(bar);
    }
  } else said.append(markdown(msg.text));

  const actions = msg.status === "waiting" || msg.status === "streaming"
    ? []
    : [
        moreButton(msg.who === "me" ? "your message" : "Kern's reply", () => [
          { label: "Remember this", act: () => fillBox(rememberDraft(msg)) },
          { label: "Copy", act: () => void navigator.clipboard?.writeText(msg.who === "kern" ? plain(msg.text) : msg.text).catch(() => {}) },
        ]),
      ];
  const head = el("p", { className: "who" }, el("span", {}, (msg.who === "me" ? "You" : "Kern") + " · " + time(msg.at)), ...actions);
  const parts: Node[] = [head, said];
  if (msg.doing) parts.push(el("p", { className: "count late" }, msg.doing));
  else if (msg.status === "waiting") parts.push(el("p", { className: "count late" }, "Thinking"));
  const note = degradedNote(msg.degraded);
  if (note) parts.push(el("p", { className: "count" }, note));
  if (msg.confirm) parts.push(confirmation(msg));
  const node = el("div", { className: `msg ${msg.who}` + (msg.status === "error" ? " error" : "") }, ...parts);
  drawn.set(msg.id, node);
  return node;
}

/** The server's question about a held write, and Yes / No that send its token. */
function confirmation(msg: Msg): HTMLElement {
  const c = msg.confirm!;
  const box = el("div", { className: "confirm" }, el("p", {}, c.question));
  if (c.answer) {
    box.append(el("p", { className: "count" }, c.answer === "expired" ? "Not done: it lapsed" : c.answer === "yes" ? "You said yes" : "You said no"));
    return box;
  }
  const answer = (a: "yes" | "no") => (): void => void send(a === "yes" ? "Yes" : "No", { msg, answer: a });
  const yes = button("accent", answer("yes"), "Yes", "Yes: " + c.question);
  const no = button("wide", answer("no"), "No", "No: " + c.question);
  for (const b of [yes, no]) b.disabled = kern.busy || !!kern.off;
  box.append(el("div", { className: "yesno" }, yes, no));
  return box;
}

/** What the tab shows, newest exchange first under the box at the top. */
export function kernView(): Node[] {
  drawn.clear();
  if (!kern.origin) return [empty("Kern isn't set up on this Kitchen Brain.")];
  if (!kern.token) return [pairingForm()];
  const out: Node[] = [];
  if (kern.off) out.push(lead("Kern is off · " + kern.off, undefined, "off"));
  else if (!state.online) out.push(lead("Offline. Kern needs a connection."));
  const turns: Msg[][] = [];
  for (const m of kern.messages) {
    if (m.who === "me" || !turns.length) turns.push([m]);
    else turns[turns.length - 1]!.push(m);
  }
  if (!turns.length) out.push(empty("Ask about the kitchen, or say remember…"));
  for (const turn of turns.reverse()) out.push(el("section", { className: "turn" }, ...turn.map(message)));
  if (turns.length) out.push(lead("", button("link", clearConversation, "Clear this conversation"), "foot"));
  return out;
}

/** Paste the pairing code from the QR (or open the QR's link on this phone). */
export function pairingForm(): HTMLElement {
  const code = el("input", { type: "password", placeholder: "Pairing code", autocomplete: "off", autocapitalize: "none", enterKeyHint: "done", ariaLabel: "Kern pairing code" });
  code.value = offered;
  const said = el("p", { className: "count" }, pairSaid);
  const go = el("button", { type: "submit", className: "wide accent" }, "Pair");
  const form = el("form", { className: "pairing" }, el("p", { className: "review" }, "Pair this phone with Kern."), el("div", { className: "newaisle" }, code), go, said);
  if (offered && inSafari()) {
    const copy = button("wide", () => {
      navigator.clipboard.writeText(offered).then(
        () => (said.textContent = "Copied. Open Kitchen from your Home Screen and paste it there."),
        () => {
          code.type = "text"; // a password box can't be copied by hand
          code.select();
          said.textContent = "Couldn't copy it. Copy it from the box.";
        },
      );
    }, "Copy for the Home Screen app");
    form.insertBefore(copy, go);
    go.textContent = "Pair Safari instead";
    go.className = "wide";
  }
  form.onsubmit = async (event) => {
    event.preventDefault();
    go.disabled = true;
    said.textContent = "Pairing…";
    const why = await pair(code.value);
    go.disabled = false;
    said.textContent = why ?? "";
  };
  return form;
}

/** The composer's state: on only when Kern can take a message. */
export const canSend = (): boolean => !!kern.origin && !!kern.token && !kern.off && state.online && !kern.busy;
