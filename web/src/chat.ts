// The Gemmy tab: one chat, oldest to newest, yours on the right and Gemmy's across the page.
// Every message keeps its own node, so nothing on screen is rebuilt while a reply arrives: only that reply's words are.
// Gemmy's words are drawn by markdown.ts as text: no HTML, no images, safe links.
import { button, el, icon } from "./dom";
import type { Chat, Msg, Source } from "./chats";
import { answer, canRetry, canSend, chat, deleteChat, kern, last, newChat, openChat, rememberDraft, renameChat, retry, send } from "./kern";
import { degradedNote } from "./kern-note";
import { plain, render as markdown } from "./markdown";
import { moreButton, type MenuAction } from "./menu";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { close, open } from "./sheet";
import { state } from "./state";

const still = matchMedia("(prefers-reduced-motion: reduce)");
const EASE = "cubic-bezier(.23, 1, .32, 1)";

/** What the box can be asked to do (composer.ts). */
export const box = {
  fill: (_text: string): void => {},
  edit: (_msg: Msg): void => {},
};

// ---- days and times --------------------------------------------------------------

const clock = (at: number): string => new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

/** "Today", "Yesterday", "Monday" this past week, else "Dec 3" (with the year when it isn't this one). */
export function dayName(at: number, now = Date.now()): string {
  const midnight = (t: number): number => new Date(t).setHours(0, 0, 0, 0);
  const days = Math.round((midnight(now) - midnight(at)) / 86_400_000);
  if (days <= 0) return "Today";
  if (days === 1) return "Yesterday";
  const d = new Date(at);
  if (days < 7) return d.toLocaleDateString([], { weekday: "long" });
  return d.toLocaleDateString([], { month: "short", day: "numeric", ...(d.getFullYear() === new Date(now).getFullYear() ? {} : { year: "numeric" }) });
}

/** A time shows at the start, on a new day, and after an hour of quiet. Nowhere else. */
export const showsTime = (msg: Msg, before?: Msg): boolean =>
  !before || msg.at - before.at > 3_600_000 || new Date(msg.at).toDateString() !== new Date(before.at).toDateString();

// ---- small actions -----------------------------------------------------------------

/** Copy, on the plain-http LAN address too, where there's no clipboard API. */
async function copyText(words: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(words);
    return true;
  } catch {
    const area = el("textarea", { value: words, readOnly: true, className: "sr" });
    document.body.append(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    return ok;
  }
}

function copyButton(words: () => string, label: string): HTMLButtonElement {
  const b = button("act", () => {
    void copyText(words()).then((ok) => {
      if (!ok) return notify("Couldn't copy that");
      b.replaceChildren(icon("done"));
      b.ariaLabel = "Copied";
      setTimeout(() => {
        b.replaceChildren(icon("copy"));
        b.ariaLabel = label;
      }, 1500);
    });
  }, icon("copy"), label);
  return b;
}

// ---- one message ---------------------------------------------------------------------

/** What each reply is doing before its words come. After a while it says it's still at it. */
const slow = new Set<string>();
function working(msg: Msg): string {
  if (msg.doing) return msg.doing;
  return slow.has(msg.id) ? "Still working on it" : "Working on it";
}

function words(msg: Msg): Node[] {
  const drawn = markdown(msg.text);
  for (const pre of drawn.querySelectorAll("pre")) {
    const wrap = el("div", { className: "codebox" });
    pre.replaceWith(wrap);
    pre.tabIndex = 0;
    wrap.append(pre, copyButton(() => pre.textContent ?? "", "Copy this code"));
  }
  return [...drawn.childNodes];
}

/** Links to what a web answer was built from, and the names of the documents. */
function sources(list: Source[]): HTMLElement {
  return el(
    "ul",
    { className: "sources", ariaLabel: "Where this came from" },
    ...list.map((s) => {
      if (s.kind === "document") return el("li", {}, el("span", { className: "source" }, el("b", {}, s.title), ...(s.locator ? [el("small", {}, s.locator)] : [])));
      const host = new URL(s.url!).hostname.replace(/^www\./, "");
      const a = el("a", { className: "source", href: s.url!, target: "_blank", rel: "noopener noreferrer nofollow", referrerPolicy: "no-referrer" }, el("b", {}, s.title), ...(s.title === host ? [] : [el("small", {}, host)]), icon("out"));
      return el("li", {}, a);
    }),
  );
}

/** The server's question about a held write, and Yes / No that send its token. */
function confirmation(msg: Msg): HTMLElement {
  const c = msg.confirm!;
  const node = el("div", { className: "confirm", role: "group", ariaLabel: c.question }, el("p", {}, c.question));
  if (c.answer) {
    node.append(el("p", { className: "count" }, c.answer === "expired" ? "Not done: you moved on" : c.answer === "yes" ? "You said yes" : "You said no"));
    return node;
  }
  const yes = button("accent", () => void answer(msg, "yes"), "Yes", "Yes: " + c.question);
  const no = button("wide", () => void answer(msg, "no"), "No", "No: " + c.question);
  for (const b of [yes, no]) b.disabled = !canSend();
  node.append(el("div", { className: "yesno" }, yes, no));
  return node;
}

function mine(msg: Msg, newest: boolean): HTMLElement {
  const more = (): MenuAction[] => [
    { label: "Copy", act: () => void copyText(msg.text).then((ok) => notify(ok ? "Copied" : "Couldn't copy that")) },
    ...(newest && !msg.answered && canSend() ? [{ label: "Edit and resend", act: () => box.edit(msg) }] : []),
    { label: "Remember this", act: () => box.fill(rememberDraft(msg)) },
  ];
  return el("div", { className: "msg me" }, el("span", { className: "sr" }, "You: "), moreButton("your message", more), el("div", { className: "bubble" }, msg.text));
}

function theirs(msg: Msg, newest: boolean): HTMLElement {
  const said = el("div", { className: "said" });
  const parts: Node[] = [el("span", { className: "sr" }, "Gemmy: "), said];
  const coming = msg.status === "waiting" || msg.status === "streaming";
  const node = el("div", { className: `msg kern ${msg.status ?? "done"}` });
  if (coming) {
    parts.push(el("p", { className: "working" }));
    node.ariaBusy = "true";
    node.append(...parts);
    fillReply(node, msg);
    if (!slow.has(msg.id))
      setTimeout(() => {
        slow.add(msg.id);
        if (msg.status === "waiting" && node.isConnected) fillReply(node, msg);
      }, 10_000);
    return node;
  }
  said.append(...words(msg));
  if (msg.status === "stopped") parts.push(el("p", { className: "count note" }, "Stopped"), el("p", { className: "small" }, "If it had already started something, that may still finish."));
  if (msg.status === "cut") parts.push(el("p", { className: "count note" }, msg.text ? "Got cut off here" : "The answer didn't make it back"));
  const note = msg.offer ? null : degradedNote(msg.degraded); // the offer already says what went wrong
  if (note) parts.push(el("p", { className: "count note" }, note));
  if (msg.sources?.length) parts.push(sources(msg.sources));
  if (msg.confirm) parts.push(confirmation(msg));
  if (newest && msg.choices?.length) {
    const picks = msg.choices.map((c) => Object.assign(button("choice", () => void send(c.send), c.label), { disabled: !canSend() }));
    parts.push(el("div", { className: "picks", role: "group", ariaLabel: "Pick one" }, ...picks));
  }
  if (newest && msg.offer) parts.push(Object.assign(button("wide", () => void retry(true), "Use the API instead"), { disabled: !canSend() }), el("p", { className: "small" }, "That one costs a little."));
  // After an answer that asks something back, the answer to it is the next thing to tap, not these.
  const acts: Node[] = [];
  if (msg.text && msg.status !== "error") acts.push(copyButton(() => plain(msg.text), "Copy Gemmy's reply"));
  if (newest && canRetry() && !(msg.confirm && !msg.confirm.answer)) acts.push(Object.assign(button("act", () => void retry(), icon("again"), "Try again"), { disabled: !canSend() }));
  if (msg.text && msg.status !== "error") acts.push(moreButton("Gemmy's reply", () => [{ label: "Remember this", act: () => box.fill(rememberDraft(msg)) }]));
  if (msg.status === "error" || msg.status === "cut" || msg.status === "stopped") {
    // Here trying again is the point, so it says so.
    if (newest && canRetry()) parts.push(Object.assign(button("link", () => void retry(), "Try again"), { disabled: !canSend() }));
  } else if (acts.length) parts.push(el("div", { className: "acts" }, ...acts));
  node.append(...parts);
  return node;
}

/** The words so far, and what it's doing, in a reply that's still coming. */
function fillReply(node: HTMLElement, msg: Msg): void {
  node.className = `msg kern ${msg.status}`;
  node.querySelector(".said")!.replaceChildren(...words(msg));
  const line = node.querySelector<HTMLElement>(".working")!;
  const now = msg.text && !msg.doing ? "" : working(msg);
  if (line.textContent !== now) line.textContent = now;
  line.hidden = !now;
}

// ---- the log ----------------------------------------------------------------------------

/** Not a live region itself: words arriving one by one would never let a screen reader finish. `heard` says it once. */
const log = el("div", { className: "log", role: "log", ariaLabel: "Chat with Gemmy" });
log.setAttribute("aria-live", "off");
const heard = el("p", { className: "sr", role: "status" });
const root = el("div", { className: "chat" }, log, heard);
export const chatRoot: HTMLElement = root;

const nodes = new Map<string, { look: string; node: HTMLElement }>();
let shownChat = "";
let frame = 0;
const pending = new Set<Msg>();

/** New words for one reply: at most one drawing per frame, however fast they come. */
export function paintReply(msg: Msg): void {
  pending.add(msg);
  frame ||= requestAnimationFrame(() => {
    frame = 0;
    for (const m of pending) {
      const has = nodes.get(m.id);
      if (has?.node.isConnected && (m.status === "waiting" || m.status === "streaming")) fillReply(has.node, m);
    }
    pending.clear();
  });
}

/** What a screen reader hears: that it's working, then the whole answer, once. */
export function announce(what: string): void {
  if (state.view === "kern") heard.textContent = what;
}

/** Four things that work today. The last one waits in the box for the rest of the sentence. */
const STARTERS: { kind: string; words: string; fill?: boolean }[] = [
  { kind: "Lights", words: "Turn off the lights" },
  { kind: "List", words: "What's on the shopping list?" },
  { kind: "Web", words: "What's in the news today?" },
  { kind: "Remember", words: "Remember that ", fill: true },
];

function welcome(): HTMLElement {
  const rows = STARTERS.map((s) => {
    const shown = s.fill ? s.words.trim() + "…" : s.words;
    const go = button("body", () => (s.fill ? box.fill(s.words) : void send(s.words)), el("span", { className: "kind" }, s.kind));
    go.append(el("span", { className: "text" }, shown));
    if (!s.fill) go.disabled = !canSend();
    return el("li", {}, go);
  });
  return el("div", { className: "welcome" }, icon("kern"), el("p", { className: "hello" }, "What do you need?"), el("ul", {}, ...rows));
}

function draw(): void {
  const all = chat()?.messages ?? [];
  const l = last();
  const newest = l?.reply ?? l?.mine;
  const flags = `${canSend()}`;
  const want: [string, string, () => HTMLElement][] = [];
  if (!all.length) want.push(["welcome", flags, welcome]);
  all.forEach((m, n) => {
    if (showsTime(m, all[n - 1])) want.push(["t" + m.id, dayName(m.at), () => el("p", { className: "when" }, el("span", {}, `${dayName(m.at)} ${clock(m.at)}`))]);
    const coming = m.status === "waiting" || m.status === "streaming";
    const active = m === newest || m === l?.mine;
    const look = coming ? "coming" : JSON.stringify([m, active, active || (m.confirm && !m.confirm.answer) ? flags : ""]);
    want.push([m.id, look, () => (m.who === "me" ? mine(m, active) : theirs(m, active))]);
  });
  // Your message with no reply after it: the app closed before one could even start.
  if (l && !l.reply) want.push(["nothing", flags, () => theirs({ id: "nothing", who: "kern", text: "", at: 0, status: "cut" }, true)]);
  const fresh = shownChat === kern.open;
  want.forEach(([key, look, make], at) => {
    let has = nodes.get(key);
    const isNew = !has;
    if (has?.look !== look) {
      const node = make();
      has?.node.replaceWith(node);
      nodes.set(key, (has = { look, node }));
    }
    if (log.children[at] !== has.node) log.insertBefore(has.node, log.children[at] ?? null);
    if (isNew && fresh && !still.matches) has.node.animate([{ opacity: 0, transform: "translateY(8px)" }, {}], { duration: 200, easing: EASE });
  });
  while (log.children.length > want.length) log.lastElementChild!.remove();
  const keys = new Set(want.map(([key]) => key));
  for (const key of nodes.keys()) if (!keys.has(key)) nodes.delete(key);
  shownChat = kern.open;
}

/** What the tab shows. Paired, it's always the same node, so scrolling and focus stay put. */
export function chatView(): Node[] {
  if (!kern.origin) return [el("p", { className: "empty" }, "Gemmy isn't set up on this Kitchen Brain.")];
  if (!kern.token) return [pairingForm()];
  draw();
  return [root];
}

// ---- the chats --------------------------------------------------------------------------

export function openChats(): void {
  const rows = kern.chats.map((c) => {
    const on = c.id === kern.open;
    const go = button("body", () => (openChat(c.id), close()), el("span", { className: "text" }, el("span", {}, c.title)));
    go.append(el("span", { className: "trail" }, dayName(c.at) === "Today" ? clock(c.at) : dayName(c.at)));
    if (on) go.ariaCurrent = "true";
    const more = moreButton(c.title, () => [
      { label: "Rename", act: () => openRename(c) },
      {
        label: "Delete",
        cls: "danger",
        act: () => {
          const back = deleteChat(c.id);
          openChats();
          notify("Chat deleted", () => (back(), openChats()));
        },
      },
    ]);
    return el("li", {}, go, more);
  });
  open(
    "Chats",
    button("wide", () => (newChat(), close()), "New chat"),
    rows.length ? el("ul", { className: "chatlist" }, ...rows) : el("p", { className: "empty" }, "No chats yet."),
    ...(rows.length ? [el("p", { className: "count about" }, "Kept on this phone")] : []),
  );
}

function openRename(c: Chat): void {
  const name = el("input", { type: "text", value: c.title, maxLength: 60, enterKeyHint: "done", autocapitalize: "sentences" });
  const form = el("form", {}, el("label", { className: "field" }, el("span", {}, "Name"), name), el("button", { className: "wide accent" }, "Save"));
  form.onsubmit = (event) => {
    event.preventDefault();
    renameChat(c.id, name.value);
    openChats();
  };
  open("Rename chat", form, button("link back", openChats, "Chats"));
  name.focus();
  name.select();
}

/** The header's own buttons for this tab. */
export function wireChats(chats: HTMLElement, fresh: HTMLElement): void {
  chats.append(icon("chats"));
  chats.onclick = openChats;
  fresh.append(icon("newchat"));
  fresh.onclick = () => {
    newChat();
    box.fill("");
  };
}
