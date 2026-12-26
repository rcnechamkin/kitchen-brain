// The Gemmy thread: every ask is a heading, and what came of it is written underneath. Oldest at the top, the newest
// against the box. Every exchange keeps its own node, so nothing on screen is rebuilt while a reply arrives: only that
// reply's words are. Gemmy's words are drawn by markdown.ts as text: no HTML, no images, safe links.
// The design: docs/kern-tab.md, "The thread".
import { exchanges, type Chat, type Choice, type Exchange, type Msg, type Source, type Turn } from "./chats";
import { button, el, icon } from "./dom";
import { answer, canRetry, canSend, chat, choose, crossStep, deleteChat, follow, isUndoing, keepIt, kern, newChat, openChat, retry, send, undo, check, failedButton, openQuestion } from "./kern";
import { degradedNote } from "./kern-note";
import { plain, render as markdown } from "./markdown";
import { openMenu, type MenuAction } from "./menu";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { closePanel, openPanel } from "./panel";
import { actionOf, confirmedLine, isWrite, outcomeLine, shownRows, type Result, type ResultRow } from "./results";
import { yearOf } from "./signs";
import { state } from "./state";
import { talk } from "./talk";
import { asking, clock, dayName, failed, lastReply, outcomeOf, picking, replies, sameDay, splitLead, ticked, briefly } from "./words";

const still = matchMedia("(prefers-reduced-motion: reduce)");

/** What the box can be asked to do (composer.ts). */
export const box = {
  fill: (_text: string): void => {},
  edit: (_msg: Msg): void => {},
};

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
const copied = (words: string): void => void copyText(words).then((ok) => notify(ok ? "Copied" : "Couldn't copy that"));

// The pen tick from the design (20 x 20.5), sitting on the words' baseline.
const TICK = '<svg viewBox="0 0 20 20.5" aria-hidden="true"><path pathLength="1" d="M3.33333 15.1667C5 16.1667 6.16667 17.5 7.16667 19.5C9.66667 14.1667 12.8333 10.8333 17.0833 8.16667"/></svg>';
const tickMark = (draw = false): HTMLElement => el("span", { className: "tick" + (draw ? " draw" : ""), innerHTML: TICK });
const chevron = (): HTMLElement => el("span", { className: "chev", innerHTML: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 5.5l6.5 6.5L9 18.5"/></svg>' });
const offline = <T extends HTMLButtonElement>(b: T): T => Object.assign(b, { disabled: !canSend() });

// ---- one reply -------------------------------------------------------------------------

const slow = new Set<string>();
const working = (msg: Msg): string => msg.doing || (slow.has(msg.id) ? "Still working on it" : "Working on it");

/** A real numbered list is steps: tap one to cross it off. Returns how many, and how many are crossed. */
function steps(into: DocumentFragment, msg: Msg): void {
  let n = 0;
  const done = new Set(msg.done ?? []);
  for (const ol of [...into.children].filter((c): c is HTMLOListElement => c.tagName === "OL")) {
    const rows = [...ol.children].map((li, i) => {
      const at = n++;
      const crossed = done.has(at);
      const mark = crossed ? tickMark() : el("span", { className: "num" }, String(ol.start + i));
      const words = el("span", { className: "words" }, ...li.childNodes);
      const go = button("step" + (crossed ? " crossed" : ""), () => crossStep(msg, at), mark);
      go.append(words);
      go.ariaPressed = String(crossed);
      return el("li", {}, go);
    });
    ol.replaceWith(el("ul", { className: "stepsdone" }, ...rows));
  }
}

/** How many numbered steps a reply has, as drawn. */
export const stepsIn = (msg: Msg): number => [...markdown(msg.text).children].filter((c) => c.tagName === "OL").reduce((n, ol) => n + ol.children.length, 0);

function words(msg: Msg, text: string, leads: boolean): HTMLElement {
  const said = el("div", { className: "said" });
  const part = (md: string, cls = ""): void => {
    const drawn = markdown(md);
    steps(drawn, msg);
    for (const pre of drawn.querySelectorAll("pre")) {
      const wrap = el("div", { className: "codebox" });
      pre.replaceWith(wrap);
      pre.tabIndex = 0;
      wrap.append(pre, button("act", () => copied(pre.textContent ?? ""), icon("copy"), "Copy this code"));
    }
    if (cls && drawn.firstElementChild) drawn.firstElementChild.className = cls;
    said.append(drawn);
  };
  const split = leads ? splitLead(text, !!msg.sources?.length) : null;
  if (split && (split.rest || msg.sources?.length)) {
    part(split.lead, "first");
    if (split.rest) part(split.rest);
  } else part(text);
  return said;
}

/** A label, and the quieter line under it. */
const two = (label: string, sub = ""): HTMLElement => el("span", { className: "rl" }, el("span", { className: "lb" }, label), ...(sub ? [el("small", {}, sub)] : []));

/** A row's words on the left, and whatever goes on the right. */
function line(label: string, sub: string, end?: Node | string, cls = ""): HTMLElement {
  const text = two(label, sub);
  return el("li", { className: "row " + cls }, text, ...(end === undefined || end === "" ? [] : [end]));
}

const eventTime = (x: ResultRow): string => (x.allDay || !x.start ? "" : clock(Date.parse(x.start)));

function resultRows(r: Result, msg: Msg, at: number, live: boolean): Node[] {
  const list = el("ul", { className: "rows" });
  const fill = (open: boolean): void => {
    const shown = shownRows(r, open);
    list.replaceChildren(
      ...shown.rows.map(({ row, word, warn }) => {
        if (r.kind === "events") {
          const li = el("li", { className: "row event" }, el("span", { className: "when" }, eventTime(row) || "All day"), two(row.label, row.detail));
          return li;
        }
        if (r.kind === "dishes") {
          const need = row.missing?.length ? "Needs " + row.missing.join(", ") : row.state === "ready" ? "You have everything" : (row.detail ?? "");
          const add =
            row.send && !row.sent && live
              ? offline(button("do", () => void follow(msg, at, row.send!), row.missing?.length === 1 ? `Add ${row.missing[0]!.toLowerCase()}` : "Add missing"))
              : undefined;
          return line(row.label, need, add, "two");
        }
        return line(row.label, row.detail ?? "", word ? el("span", { className: "state" + (warn ? " warn" : "") }, word) : "", row.detail ? "two" : "");
      }),
      ...(shown.more
        ? [el("li", { className: "row" }, open || shown.more === (r.more ?? 0) ? el("span", { className: "state" }, `${shown.more} more`) : button("do", () => fill(true), `${shown.more} more`))]
        : []),
    );
  };
  fill(false);
  return list.children.length ? [list] : [];
}

/** One light changed: the same well it has on Home, as full as it is now. */
function lightMark(r: Result): Node[] {
  const [one] = r.rows;
  if (r.kind !== "device" || r.rows.length !== 1 || r.after || !one || (one.state && one.state !== "done") || !/light|lamp|bulb/i.test(one.label)) return [];
  const level = el("i", {});
  level.style.transform = `scaleY(${r.action === "off" ? 0 : Math.min(100, one.value ?? 100) / 100})`;
  return [el("span", { className: "well", ariaHidden: "true" }, level)];
}

function resultBlock(r: Result, turn: Turn, at: number, live: boolean): HTMLElement {
  const msg = turn.reply!;
  const block = el("div", { className: "group " + r.kind });
  // After a Yes, one line remains: the question already said what it was.
  const once = turn.mine.answered ? confirmedLine(r) : "";
  const said = once || outcomeLine(r);
  const act = actionOf(r);
  if (said || act) {
    const head = el("div", { className: "head" }, ...lightMark(r), el("p", {}, said));
    if (act?.undo) {
      const busy = isUndoing(act.undo);
      head.append(Object.assign(button("do", () => void undo(msg, at), busy ? "Undoing" : act.label), { disabled: busy || !!kern.off || !state.online }));
    } else if (act?.send && live) head.append(offline(button("do", () => void follow(msg, at, act.send!), act.label)));
    block.append(head);
  }
  if (r.kind === "events") {
    const first = r.rows.find((x) => x.start);
    if (first) block.append(el("p", { className: "dayhead" }, new Date(first.start!.length === 10 ? first.start + "T12:00" : first.start!).toLocaleDateString("en", { weekday: "long", day: "numeric", month: "long" }).replace(/^(\w+), (\w+) (\d+)$/, "$1 $3 $2")));
    if (!r.rows.length) block.append(el("div", { className: "head" }, el("p", {}, "Nothing on the calendar.")));
  }
  if (!once) block.append(...resultRows(r, msg, at, live));
  return block;
}

/** Numbered rows: what a web or document answer was built from. */
function sources(list: Source[]): HTMLElement {
  return el(
    "ul",
    { className: "sources", ariaLabel: "Where this came from" },
    ...list.map((s, i) => {
      const n = el("span", { className: "num" }, String(i + 1));
      const under = s.kind === "web" ? new URL(s.url!).hostname.replace(/^www\./, "") : (s.locator ?? "");
      const text = two(s.title, under === s.title ? "" : under);
      if (s.kind === "document") return el("li", {}, el("div", { className: "source" }, n, text));
      return el("li", {}, el("a", { className: "source", href: s.url!, target: "_blank", rel: "noopener noreferrer nofollow", referrerPolicy: "no-referrer" }, n, text, icon("out")));
    }),
  );
}

/** What the two buttons are called: the act the question names, else Yes and No. */
export function answers(question: string): [string, string] {
  const act = question.replace(/\?\s*$/, "");
  const verb = /^(Add|Remove|Ask Avrana|Turn on|Turn off)\b/.exec(act)?.[1];
  if (!verb) return ["Yes", "No"];
  const lit = /\blights$/i.test(act) ? (verb === "Turn off" ? "Leave them on" : "Leave them off") : "Leave as is";
  const no = verb === "Add" ? "Don't add" : verb === "Remove" ? "Keep it" : verb === "Ask Avrana" ? "Don't ask" : lit;
  return [act.length <= 34 ? act : verb, no];
}

/** The server's question about a held write, and two full-width buttons that send its token. */
function confirmation(msg: Msg, live: boolean): Node[] {
  const c = msg.confirm!;
  if (c.answer === "expired") return [el("p", { className: "line soft" }, "Not done.")];
  if (c.answer) return [];
  if (!asking(msg) || !live) return [el("p", { className: "ask19" }, c.question), el("p", { className: "line soft" }, "Too late for that one. Ask again.")];
  const [doIt, leave] = answers(c.question);
  const yes = offline(button("accent", () => void answer(msg, "yes"), c.yes ?? doIt, `${c.yes ?? doIt}: ${c.question}`));
  const no = offline(button("wide", () => void answer(msg, "no"), c.no ?? leave, `${c.no ?? leave}: ${c.question}`));
  const group = el("div", { className: "yesno", role: "group", ariaLabel: c.question }, yes, no);
  group.dataset.open = "";
  return [el("p", { className: "ask19" }, c.question), group];
}

/** "Want me to remember that?", with the words it would keep. Nothing is kept until yes. */
function keeps(msg: Msg, live: boolean): Node[] {
  const k = msg.keep!;
  if (k.answer === "yes") return [el("p", { className: "line soft" }, "Gemmy will remember that.")];
  if (k.answer || !live) return [];
  const q = "Want me to remember that?";
  const yes = offline(button("accent", () => void keepIt(msg, true), "Remember it", `Remember it: ${k.text}`));
  const no = button("wide", () => void keepIt(msg, false), "No thanks");
  return [
    el("div", { className: "keeps", role: "group", ariaLabel: q },
      el("p", { className: "ask19" }, q),
      el("p", { className: "line soft" }, `“${k.text}”`, ...(k.replaces ? [el("small", {}, `Instead of “${k.replaces.text}”`)] : [])),
      ...(k.failed ? [el("p", { className: "small problem", role: "status" }, "Couldn't save that. Try again.")] : []),
      el("div", { className: "yesno" }, yes, no)),
  ];
}

/** Which one? Full-width rows; once tapped, only the one chosen stays. */
function picks(msg: Msg, live: boolean): HTMLElement {
  const row = (c: Choice, tap: boolean): HTMLElement => {
    const film = yearOf(c.label, c.detail);
    // Two of the same name: the year is what tells them apart, so it's the big part.
    const text = film ? el("span", { className: "rl" }, el("b", { className: "num" }, film.year), el("span", { className: "bill" }, film.label), ...(film.detail ? [el("small", {}, film.detail)] : [])) : two(c.label, c.detail);
    if (tap && film) {
      const go = offline(button("choice", () => void choose(msg, c), text));
      go.append(el("span", { className: "btn watch" }, "This one"));
      return el("li", { className: "row film" }, go);
    }
    if (!tap) return el("li", { className: "row two chosen" }, text);
    const go = offline(button("choice", () => void choose(msg, c), text));
    go.append(chevron());
    return el("li", { className: "row two" }, go);
  };
  const open = live && openQuestion() === msg; // an older question is only a record now
  // "Film, not on Avrana yet" -> "Film": the last part stops being true once it's asked for.
  const kept = msg.chosen?.detail?.replace(/(^|[.,])\s*((partly |not )?on Avrana( yet)?|already asked for|Avrana can['’]t get it)\.?$/i, "");
  const list = el("ul", { className: "rows picks", ariaLabel: "Pick one" }, ...(msg.chosen ? [row({ ...msg.chosen, detail: kept }, false)] : msg.choices!.map((c) => row(c, open))));
  if (!msg.chosen && open) list.dataset.open = "";
  return list;
}

/** A send that failed: what is known, and at most one button. */
function failure(turn: Turn, live: boolean): Node[] {
  const msg = turn.reply;
  const out: Node[] = [];
  if (!msg || msg.status === "error") {
    if (!msg) out.push(el("p", { className: "line" }, "Lost the connection.\nIt may still have gone through."));
  } else if (msg.status === "cut") out.push(el("p", { className: "line" }, msg.text ? "Cut off.\nIt may still have gone through." : "Lost the connection.\nIt may still have gone through."));
  else out.push(el("p", { className: "line" }, "Stopped.\nIt may still finish."));
  const does = live ? failedButton(turn.mine, msg) : null;
  if (!does) return out;
  const go = offline(button("wide check", () => void (does === "Check" ? check(turn.mine) : retry(turn.mine)), does));
  go.dataset.open = "";
  out.push(go);
  return out;
}

/** Words so far and what it's doing, in a reply that's still coming. */
function fillComing(node: HTMLElement, msg: Msg): void {
  const said = node.querySelector<HTMLElement>(".said")!;
  said.replaceChildren(...words(msg, msg.text, false).childNodes);
  const at = node.querySelector<HTMLElement>(".working")!;
  const now = msg.text && !msg.doing ? "" : working(msg);
  if (at.textContent !== now) at.textContent = now;
  at.hidden = !now;
}

/** Say it once: the reply's own words are left out when the results already say them. */
export function showsText(msg: Msg): boolean {
  const results = msg.results;
  if (!results?.length) return true;
  // One fact ("Yes, we have eggs.") has no rows: the words are the answer.
  if (results.every((r) => r.kind === "stock" && !shownRows(r).rows.length)) return true;
  // A part with no row (something refused, a question back) is only in the words.
  const said = results.some((r) => r.rows.some((x) => x.state === "failed" || x.state === "unsure"));
  if (msg.outcome === "asked" || ((msg.outcome === "partial" || msg.outcome === "failed") && !said)) return true;
  // The model may have answered more than the rows hold; Kern's own sentences never do.
  if (msg.mode !== "llm") return false;
  const long = msg.text.length > 120 || msg.text.includes("\n");
  return results.every(isWrite) ? long : !long;
}

function reply(turn: Turn, live: boolean): Node[] {
  const msg = turn.reply;
  if (!msg) return failure(turn, live);
  if (msg.status === "waiting" || msg.status === "streaming") {
    const node = el("div", { className: "coming", ariaBusy: "true" }, el("div", { className: "said" }), el("p", { className: "working" }));
    node.dataset.reply = msg.id;
    fillComing(node, msg);
    if (!slow.has(msg.id))
      setTimeout(() => {
        slow.add(msg.id);
        const now = document.querySelector<HTMLElement>(`[data-reply="${msg.id}"]`);
        if (msg.status === "waiting" && now) fillComing(now, msg);
      }, 10_000);
    return [node];
  }
  if (msg.status === "error") {
    return [el("p", { className: "line" }, plain(msg.text).replace(/\n+/g, "\n")), ...failure(turn, live)];
  }
  const out: Node[] = [];
  msg.results?.forEach((r, at) => out.push(resultBlock(r, turn, at, live)));
  if (msg.confirm) {
    if (msg.text && showsText(msg) && msg.text !== msg.confirm.question && msg.text.length > 60) out.push(words(msg, msg.text, false));
    out.push(...confirmation(msg, live));
  } else if (msg.choices?.length) {
    if (msg.text && !msg.chosen) out.push(el("p", { className: "ask19" }, briefly(plain(msg.text))));
    out.push(picks(msg, live));
  } else if (msg.text && showsText(msg)) out.push(words(msg, msg.text, msg.status === "done" && !msg.results?.length));
  const note = msg.offer ? null : degradedNote(msg.degraded); // the offer already says what went wrong
  if (note) out.push(el("p", { className: "note" }, note));
  if (msg.sources?.length) out.push(sources(msg.sources));
  if (msg.offer && live) {
    out.push(offline(button("wide check", () => void retry(turn.mine, true), "Use the API instead")), el("p", { className: "note" }, "That one costs a little."));
  }
  if (msg.status === "cut" || msg.status === "stopped") out.push(...failure(turn, live));
  if (msg.keep) out.push(...keeps(msg, live));
  return out;
}

// ---- one exchange -------------------------------------------------------------------------

/** Asks already drawn with their tick, so only a new one draws itself. */
const hadTick = new Set<string>();

function band(c: Chat, e: Exchange, live: boolean, fresh: boolean): HTMLButtonElement {
  const done = ticked(e);
  const q = el("span", { className: "q" }, e.mine.text);
  if (done) {
    q.append(" ", tickMark(fresh && !hadTick.has(e.mine.id)), el("span", { className: "sr" }, ", done"));
    hadTick.add(e.mine.id);
  }
  const all = replies(e);
  const total = all.reduce((n, m) => n + (m.status === "done" ? stepsIn(m) : 0), 0);
  const crossed = all.reduce((n, m) => n + (m.done?.length ?? 0), 0);
  const b = button("band", () => {
    const ex = b.parentElement!;
    if (ex.classList.contains("stuck")) return void ex.scrollIntoView({ block: "start", behavior: still.matches ? "auto" : "smooth" });
    openMenu(b, menu(c, e, live), "This ask");
  }, el("span", { className: "sr" }, "You asked: "));
  b.append(q, el("span", { className: "t" }, clock(e.mine.at)));
  if (total) b.append(el("span", { className: "t count" + (crossed ? " always" : ""), ariaLabel: `${crossed} of ${total} steps done` }, `${crossed} of ${total}`));
  b.ariaHasPopup = "menu";
  return b;
}

function menu(c: Chat, e: Exchange, live: boolean): MenuAction[] {
  const last = lastReply(e);
  const said = last?.status === "done" ? [last.results?.map(outcomeLine).filter(Boolean).join(" "), plain(last.text)].find(Boolean) : "";
  return [
    { label: "Copy", act: () => copied(e.mine.text) },
    ...(said ? [{ label: "Copy the answer", act: () => copied(said) }] : []),
    ...(live && canSend() && !e.conts.length && e.reply?.status === "done" && canRetry(e.mine, e.reply) ? [{ label: "Ask again", act: () => void retry(e.mine) }] : []),
    ...(live && canSend() ? [{ label: "Edit", act: () => box.edit(e.mine) }] : []),
    {
      label: "Delete this chat",
      cls: "danger",
      act: () => {
        const back = deleteChat(c.id);
        notify("Chat deleted", back);
      },
    },
  ];
}

/** `live` is false for the tail of the chat before this one: it reads, and can still be undone, but takes no answers. */
function exchange(c: Chat, e: Exchange, live: boolean, fresh: boolean): HTMLElement {
  const node = el("section", { className: "ex" }, band(c, e, live, fresh));
  node.dataset.ask = e.mine.id;
  node.append(el("div", { className: "ans" }, ...[e, ...e.conts].flatMap((t) => reply(t, live))));
  return node;
}

// ---- the thread ----------------------------------------------------------------------------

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
      const has = log.querySelector<HTMLElement>(`[data-reply="${m.id}"]`);
      if (has && (m.status === "waiting" || m.status === "streaming")) fillComing(has, m);
    }
    pending.clear();
  });
}

/** What a screen reader hears: that it's working, then the whole answer, once. */
export function announce(what: string): void {
  if (state.view === "kern" || talk.open) heard.textContent = what;
}

/** Only on a phone where nothing was ever asked: three things that work, as they'd be typed. */
const STARTERS = ["What can we make tonight?", "Remind me to water the plants at 6", "Add oat milk and bread"];

function starters(): HTMLElement {
  const rows = STARTERS.map((s) => {
    const go = offline(button("choice", () => void send(s), two(s)));
    go.append(chevron());
    return el("li", { className: "row" }, go);
  });
  return el("ul", { className: "rows starters" }, ...rows);
}

interface Want {
  key: string;
  look: string;
  make: (fresh: boolean) => HTMLElement;
}

function wanted(): Want[] {
  const open = chat();
  if (!open) return kern.chats.length ? [] : [{ key: "starters", look: String(canSend()), make: starters }];
  const before = open.after ? kern.chats.find((c) => c.id === open.after) : undefined;
  const tail = before ? exchanges(before.messages).at(-1) : undefined;
  const all: [Chat, Exchange, boolean][] = [...(tail ? [[before!, tail, false] as [Chat, Exchange, boolean]] : []), ...exchanges(open.messages).map((e): [Chat, Exchange, boolean] => [open, e, true])];
  const want: Want[] = [];
  const flags = `${canSend()} ${!!kern.off} ${state.online}`;
  let last = Date.now();
  let lastOwner = open;
  all.forEach(([c, e, live], n) => {
    const newDay = !sameDay(e.mine.at, last) || (n === 0 && !sameDay(e.mine.at, Date.now()));
    const rule = newDay ? dayName(e.mine.at) : n > 0 && c !== lastOwner ? "New chat" : "";
    if (rule) want.push({ key: "r" + e.mine.id, look: rule, make: () => el("p", { className: "dayrule" }, el("span", {}, rule)) });
    [last, lastOwner] = [e.mine.at, c];
    const coming = replies(e).some((m) => m.status === "waiting" || m.status === "streaming");
    const busy = [e, ...e.conts].flatMap((t) => t.reply?.results ?? []).map((r) => (r.undo && isUndoing(r.undo.token) ? "u" : actionOf(r) ? "a" : "")).join("");
    // Things that change with time alone: a question or a button that has passed, a send that's gone stale.
    const age = replies(e).some(failed) ? String(kern.replay) : "";
    const newest = openQuestion();
    const look = JSON.stringify([e, live, flags, busy, age, replies(e).map((m) => [asking(m), m === newest]), coming ? "coming" : ""], (k, v) => (coming && (k === "text" || k === "doing" || k === "status") && typeof v === "string" && v !== e.mine.text ? "" : v));
    want.push({ key: e.mine.id, look, make: (fresh) => exchange(c, e, live, fresh) });
  });
  return want;
}

function draw(): void {
  const want = wanted();
  const fresh = shownChat === kern.open;
  want.forEach(({ key, look, make }, at) => {
    let has = nodes.get(key);
    const isNew = !has;
    if (has?.look !== look) {
      const node = make(fresh);
      has?.node.replaceWith(node);
      nodes.set(key, (has = { look, node }));
    }
    if (log.children[at] !== has.node) log.insertBefore(has.node, log.children[at] ?? null);
    // Rows appear once: no typing effect, nothing slides about.
    if (isNew && fresh && !still.matches) has.node.animate([{ opacity: 0 }, {}], { duration: 160, easing: "ease-out" });
  });
  while (log.children.length > want.length) log.lastElementChild!.remove();
  const keys = new Set(want.map((w) => w.key));
  for (const key of nodes.keys()) if (!keys.has(key)) nodes.delete(key);
  shownChat = kern.open;
}

/** What the tab shows. Paired, it's always the same node, so scrolling and focus stay put. */
export function chatView(): Node[] {
  if (!kern.origin) return [el("p", { className: "empty" }, "Gemmy isn't set up yet.")];
  if (!kern.token || kern.refused) return [pairingForm()];
  draw();
  return [root];
}

/** The one thing above the box that still waits for you, when it's scrolled out of sight. */
export function stillOpen(view: HTMLElement): { words: string; does: "Answer" | "Check"; go: () => void } | null {
  const open = chat();
  if (!open || !kern.token) return null;
  const seen = view.getBoundingClientRect();
  const all = exchanges(open.messages);
  for (let i = all.length - 1; i >= 0; i--) {
    const e = all[i]!;
    const last = lastReply(e);
    const question = last && (asking(last) || picking(last));
    const broke = failed(last) && !(last && (last.status as string) === "waiting");
    if (!question && !broke) continue;
    const at = log.querySelector<HTMLElement>(`[data-ask="${e.mine.id}"] [data-open]`);
    if (!at) continue;
    const r = at.getBoundingClientRect();
    if (r.top < seen.bottom - 8 && r.bottom > seen.top + 8) return null;
    return {
      words: question ? (last.confirm?.question ?? briefly(plain(last.text).split("\n")[0]!)) : `${e.mine.text}: no answer`,
      does: question ? "Answer" : "Check",
      go: () => at.scrollIntoView({ block: "center", behavior: still.matches ? "auto" : "smooth" }),
    };
  }
  return null;
}

/** Mark the ask that's stuck to the top while its answer scrolls under it. */
export function markStuck(view: HTMLElement): void {
  const top = view.getBoundingClientRect().top;
  // Big text, from the phone or the browser: the stuck ask gives up its time for room.
  const big = parseFloat(getComputedStyle(document.documentElement).fontSize) >= 22;
  for (const ex of log.querySelectorAll<HTMLElement>("section.ex")) {
    ex.classList.toggle("bigtext", big);
    const r = ex.getBoundingClientRect();
    const head = (ex.firstElementChild as HTMLElement).offsetHeight;
    ex.classList.toggle("stuck", r.top < top - 1 && r.bottom > top + head + 1);
  }
}

// ---- Earlier ------------------------------------------------------------------------------

let jump = "";
/** The ask to show once, after picking it in Earlier. */
export function takeJump(): HTMLElement | null {
  const at = jump ? log.querySelector<HTMLElement>(`[data-ask="${jump}"]`) : null;
  jump = "";
  return at;
}

const PAGE = 100;

export function openEarlier(): void {
  const all = kern.chats
    .flatMap((c) => exchanges(c.messages).map((e) => ({ c, e, said: outcomeOf(e) })))
    .sort((a, b) => b.e.mine.at - a.e.mine.at);
  const list = el("div", { className: "earlier" });
  const find = el("input", { type: "search", placeholder: "Search", ariaLabel: "Search earlier asks", autocomplete: "off", autocapitalize: "none", enterKeyHint: "search" });
  let shown = PAGE;
  const fill = (): void => {
    const typed = find.value.trim().toLowerCase();
    const hits = all.filter(({ e, said }) => !typed || [e.mine.text, said, ...replies(e).map((m) => m.text)].some((s) => s.toLowerCase().includes(typed)));
    const out: Node[] = [];
    let day = "";
    let rows: HTMLElement | null = null;
    for (const { c, e, said } of hits.slice(0, shown)) {
      const name = dayName(e.mine.at);
      if (name !== day || !rows) {
        day = name;
        rows = el("ul", { className: "rows" });
        out.push(el("p", { className: "dayrule" }, el("span", {}, name)), rows);
      }
      const go = button("choice", () => {
        openChat(c.id);
        jump = e.mine.id;
        closePanel();
      }, el("span", { className: "rl" }, el("b", {}, e.mine.text), el("small", {}, said)));
      go.append(el("span", { className: "t" }, clock(e.mine.at)));
      rows.append(el("li", { className: "row two" }, go));
    }
    if (hits.length > shown) out.push(button("do more", () => ((shown += PAGE), fill()), "Show more"));
    if (!hits.length) out.push(el("p", { className: "empty" }, typed ? "No matches." : "Nothing yet."));
    list.replaceChildren(...out);
  };
  find.oninput = () => ((shown = PAGE), fill());
  fill();
  openPanel({
    title: "Earlier",
    back: "Close",
    goBack: closePanel,
    action: { label: "New chat", act: () => (newChat(), closePanel(), box.fill("")) },
    body: el("div", { className: "panel" }, el("div", { className: "search" }, find), list),
  });
}
