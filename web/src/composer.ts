// The box at the bottom of every screen, and everything about where things sit: the box above the keyboard and the tab bar,
// growing as you type, the one "still open" line over it, and the thread staying at its newest line unless you've
// scrolled up to read.
import { box, chatRoot, markStuck, stillOpen, takeJump } from "./chat";
import { button, el, icon } from "./dom";
import { canSend, chat, kern, MAX_MESSAGE, replying, resend, send, stop } from "./kern";
import { busy, closeMenu } from "./menu";
import { closePanel, panel } from "./panel";
import { state } from "./state";
import { dropIt, finish, listen, mic, micWorks, onMic } from "./mic";
import { notify } from "./notice";
import { openTalk, talk } from "./talk";
import { clockface } from "./timers";

const $ = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;
const view = $("view");
const sheet = $("answerbody");
/** Where the conversation is showing: its own place, or the answer that slid up over another. */
const pane = (): HTMLElement => (state.view === "kern" ? view : sheet);
const form = $<HTMLFormElement>("ask");
const say = $<HTMLTextAreaElement>("say");
const go = $<HTMLButtonElement>("send");
const latest = $<HTMLButtonElement>("latest");
const note = $("asknote");
const strip = $<HTMLButtonElement>("stillopen");
const micButton = $<HTMLButtonElement>("mic");
const hearing = $("hearing");
const heard = $("heard");
const loud = $("loud").firstElementChild as HTMLElement;
const still = matchMedia("(prefers-reduced-motion: reduce)");
/** A real keyboard: Enter sends. On a phone it's a new line, and the button sends. */
const desk = matchMedia("(hover: hover) and (pointer: fine)");

/** The id of the ask being said differently, or "". */
let editing = "";

// ---- staying at the newest line ------------------------------------------------------

let stuck = true;
let lastTop = 0;
let lastHeight = 0;

const gap = (): number => pane().scrollHeight - pane().clientHeight - pane().scrollTop;
const threading = (): boolean => document.body.classList.contains("chatting") && (talk.open || !panel());

/** What depends on where the thread is scrolled to. */
function around(): void {
  latest.hidden = !threading() || stuck || gap() < 80;
  if (!threading() || state.view !== "kern") return void (strip.hidden = true);
  markStuck(view);
  const open = stillOpen(view);
  strip.hidden = !open;
  if (!open) return;
  const words = `${open.words} ${open.does}`;
  if (strip.dataset.words !== words) {
    strip.dataset.words = words;
    strip.replaceChildren(el("span", {}, open.words), el("b", {}, open.does));
  }
  strip.onclick = () => {
    stuck = false;
    open.go();
  };
}

function follow(): void {
  if (!threading()) return void around();
  if (stuck && !busy()) pane().scrollTop = pane().scrollHeight;
  around();
}

/** Scrolling up lets go at once, however little; reaching the end takes hold again. */
function scrolled(): void {
  if (!threading()) return;
  const top = pane().scrollTop;
  const shrank = pane().scrollHeight < lastHeight;
  if (gap() < 8) stuck = true;
  else if (top < lastTop - 1 && !shrank) {
    stuck = false;
    closeMenu();
  }
  lastTop = top;
  lastHeight = pane().scrollHeight;
  around();
}

export function toLatest(smooth = false): void {
  if (smooth && !still.matches) pane().scrollTo({ top: pane().scrollHeight, behavior: "smooth" });
  else {
    stuck = true;
    follow();
  }
}

/** Put the thread where it belongs after the place changed: the ask picked in Earlier, else the newest line. */
export function arrive(): void {
  const at = takeJump();
  if (!at) return toLatest();
  stuck = false;
  at.scrollIntoView({ block: "start" });
  around();
}

// ---- the keyboard -----------------------------------------------------------------------

/** iOS lays the page out behind the keyboard and only shrinks the visual viewport, so the page is fitted to that. */
function fit(): void {
  const vv = window.visualViewport;
  const at = document.activeElement;
  const writing = !!at && /^(INPUT|TEXTAREA)$/.test(at.tagName) && !at.closest("dialog");
  const up = !!vv && writing && Math.abs(vv.scale - 1) < 0.05 && innerHeight - vv.height > 120;
  document.body.classList.toggle("typing", up);
  document.body.classList.toggle("elsewhere", up && at !== say); // the keyboard is for another box: Gemmy's makes room
  document.body.style.top = up ? vv!.offsetTop + "px" : "";
  document.body.style.height = up ? vv!.height + "px" : "";
  document.body.style.bottom = up ? "auto" : "";
  if (up && scrollY) scrollTo(0, 0);
  follow();
}

// ---- the box ------------------------------------------------------------------------------

/** Up to six lines, then it scrolls. */
function grow(): void {
  say.style.height = "auto";
  const css = getComputedStyle(say);
  const most = parseFloat(css.lineHeight) * 6 + parseFloat(css.paddingTop) + parseFloat(css.paddingBottom);
  if (say.value) say.style.height = Math.min(say.scrollHeight, Math.min(most || 168, innerHeight * 0.4)) + "px";
}

const editedMsg = () => chat()?.messages.find((m) => m.id === editing);

/** What the button and the lines above the box say right now. */
export function drawComposer(): void {
  const paired = !!kern.origin && !!kern.token;
  document.body.classList.toggle("chatting", paired && (state.view === "kern" || talk.open));
  form.hidden = !paired || (state.view === "kern" ? !!panel() : kern.refused || !talk.open);
  if (form.hidden) return (dropIt(), fit());
  const stopping = replying();
  const does = stopping ? "stop" : "send";
  if (go.dataset.does !== does) {
    go.dataset.does = does;
    go.textContent = stopping ? "Stop" : "Send";
  }
  const listening = mic.state !== "off";
  say.hidden = listening;
  hearing.hidden = !listening;
  micButton.hidden = listening || stopping || !!say.value.trim() || !micWorks() || !canSend();
  go.disabled = !stopping && (!canSend() || (listening && mic.state !== "on"));
  go.hidden = !stopping && !listening && !say.value.trim();
  if (editing && !editedMsg()) editing = ""; // another chat, or it went
  const left = MAX_MESSAGE - say.value.length;
  const words = kern.off ? "Gemmy is switched off. " + kern.off : !state.online ? "You're offline. Gemmy needs a connection." : editing ? "Editing" : left < 200 ? `${left} characters left` : "";
  note.classList.toggle("off", !!kern.off);
  note.hidden = !words;
  const drop = (): void => {
    editing = "";
    put("");
  };
  if (note.dataset.words !== words) {
    note.dataset.words = words;
    note.replaceChildren(words, ...(editing && !kern.off && state.online ? [button("do", drop, "Cancel")] : []));
  }
  follow();
}

function put(text: string): void {
  say.value = text;
  grow();
  drawComposer();
}

/** The mic's own line: how long it's been listening, and that it hears you. Often redrawn, so it's not part of the page's drawing. */
function drawMic(): void {
  const words = mic.state === "writing" ? "Writing it down" : mic.state === "on" ? clockface(Math.floor((Date.now() - mic.since) / 1000)) : "Starting the mic";
  if (heard.textContent !== words) heard.textContent = words;
  loud.style.transform = `scaleX(${mic.level.toFixed(2)})`;
}

/** Done talking. `sends` is false when time ran out: the words land in the box to finish by hand. */
async function said(sends: boolean): Promise<void> {
  const got = await finish();
  if (!got) return;
  if ("said" in got) return void notify(got.said);
  put(got.words);
  if (sends) submit();
}

/** Ask Gemmy, in the bottom bar. The box is shown before this returns, so an iPhone lets it take the keyboard. */
export function askGemmy(): void {
  if (state.view === "kern") closePanel();
  else openTalk(!replying());
  drawComposer();
  say.focus();
}

/** The mic in the bottom bar: the same window, already listening. No keyboard. */
export function talkGemmy(): void {
  if (state.view !== "kern") openTalk(!replying());
  drawComposer();
  if (!canSend() || replying()) return;
  void listen(() => void said(false)).then((why) => why && notify(why));
}

/** The keyboard stays up: the next thing said is often the answer to what comes back. */
function submit(): void {
  const text = say.value;
  if (!text.trim() || !canSend()) return;
  const again = editedMsg();
  editing = "";
  put("");
  toLatest();
  void (again ? resend(again, text) : send(text));
  if (state.view !== "kern") openTalk();
}

export function wireComposer(): void {
  micButton.append(icon("mic"));
  let was: string = mic.state;
  onMic(() => {
    drawMic();
    if (was !== mic.state) drawComposer();
    was = mic.state;
  });
  micButton.onclick = () => void listen(() => void said(false)).then((why) => why && notify(why));
  $("drop").onclick = dropIt;
  document.addEventListener("visibilitychange", () => document.visibilityState === "hidden" && dropIt());
  latest.append(icon("down"));
  latest.onclick = () => toLatest(true);
  // Keep the keyboard, so the button is still under the finger when it lifts.
  for (const b of [go, latest, micButton]) b.onpointerdown = (event) => event.preventDefault();
  go.onclick = (event) => {
    if (!replying()) return; // the form sends
    event.preventDefault();
    stop();
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    if (mic.state === "on") void said(true);
    else if (!replying()) submit();
  };
  say.oninput = () => {
    grow();
    drawComposer();
  };
  say.onkeydown = (event) => {
    if (event.isComposing) return;
    if (event.key === "Enter" && !event.shiftKey && (desk.matches || event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      submit();
    } else if (event.key === "Escape" && editing) {
      editing = "";
      put("");
    }
  };
  say.enterKeyHint = desk.matches ? "send" : "enter";
  for (const kind of ["focusin", "focusout"]) document.addEventListener(kind, () => setTimeout(fit, 0));
  window.visualViewport?.addEventListener("resize", fit);
  window.visualViewport?.addEventListener("scroll", fit);
  for (const p of [view, sheet]) p.addEventListener("scroll", scrolled, { passive: true });
  // Only a real pull downwards puts the keyboard away: a wet finger's jitter doesn't.
  let from = 0;
  for (const p of [view, sheet]) {
    p.addEventListener("touchstart", (event) => void (from = event.touches[0]?.clientY ?? 0), { passive: true });
    p.addEventListener(
      "touchmove",
      (event) => {
        if (document.activeElement === say && (event.touches[0]?.clientY ?? from) - from > 60) say.blur();
      },
      { passive: true },
    );
  }
  new ResizeObserver(follow).observe(chatRoot);
  for (const p of [view, sheet]) new ResizeObserver(follow).observe(p);

  const fill = (text: string, edit = ""): void => {
    if (state.view === "kern") closePanel();
    editing = edit;
    put(text);
    if (!text && !desk.matches) return; // a new chat on a phone: the box, not the keyboard
    say.focus();
    say.setSelectionRange(text.length, text.length);
  };
  box.fill = (text) => fill(text);
  box.edit = (msg) => fill(msg.text, msg.id);
}
