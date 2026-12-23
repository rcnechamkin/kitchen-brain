// The Gemmy tab's box at the bottom, and everything about where things sit: the box above the keyboard and the
// tab bar, growing as you type, and the chat staying at its newest line unless you've scrolled up to read.
import { box, chatRoot } from "./chat";
import { button, icon } from "./dom";
import { canSend, kern, last, MAX_MESSAGE, replying, resend, send, stop } from "./kern";
import { busy, closeMenu } from "./menu";
import { state } from "./state";

const $ = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;
const view = $("view");
const form = $<HTMLFormElement>("ask");
const say = $<HTMLTextAreaElement>("say");
const go = $<HTMLButtonElement>("send");
const latest = $<HTMLButtonElement>("latest");
const note = $("asknote");
const still = matchMedia("(prefers-reduced-motion: reduce)");
/** A real keyboard: Enter sends. On a phone it's a new line, and the button sends. */
const desk = matchMedia("(hover: hover) and (pointer: fine)");

let editing = "";

// ---- staying at the newest line ------------------------------------------------------

let stuck = true;
let lastTop = 0;
let lastHeight = 0;

const gap = (): number => view.scrollHeight - view.clientHeight - view.scrollTop;

function follow(): void {
  if (!document.body.classList.contains("chatting")) return;
  if (stuck && !busy()) view.scrollTop = view.scrollHeight;
  latest.hidden = stuck || gap() < 80;
}

/** Scrolling up lets go at once, however little; reaching the end takes hold again. */
function scrolled(): void {
  if (!document.body.classList.contains("chatting")) return;
  const top = view.scrollTop;
  const shrank = view.scrollHeight < lastHeight;
  if (gap() < 8) stuck = true;
  else if (top < lastTop - 1 && !shrank) {
    stuck = false;
    closeMenu();
  }
  lastTop = top;
  lastHeight = view.scrollHeight;
  latest.hidden = stuck || gap() < 80;
  document.body.classList.toggle("scrolled", top > 4);
}

export function toLatest(smooth = false): void {
  if (smooth && !still.matches) view.scrollTo({ top: view.scrollHeight, behavior: "smooth" });
  else {
    stuck = true;
    follow();
  }
}

// ---- the keyboard -----------------------------------------------------------------------

/** iOS lays the page out behind the keyboard and only shrinks the visual viewport, so the chat is fitted to that. */
function fit(): void {
  const vv = window.visualViewport;
  const up = !!vv && document.body.classList.contains("chatting") && document.activeElement === say && Math.abs(vv.scale - 1) < 0.05 && innerHeight - vv.height > 120;
  document.body.classList.toggle("typing", up);
  document.body.style.top = up ? vv!.offsetTop + "px" : "";
  document.body.style.height = up ? vv!.height + "px" : "";
  document.body.style.bottom = up ? "auto" : "";
  if (up && scrollY) scrollTo(0, 0);
  follow();
}

// ---- the box ------------------------------------------------------------------------------

function grow(): void {
  say.style.height = "auto";
  say.style.height = Math.min(say.scrollHeight, Math.max(120, innerHeight * 0.3)) + "px";
}

/** What the button and the line above the box say right now. */
export function drawComposer(): void {
  const talking = state.view === "kern" && !!kern.origin && !!kern.token;
  document.body.classList.toggle("chatting", talking);
  form.hidden = !talking;
  if (!talking) {
    document.body.classList.toggle("scrolled", scrollY > 4);
    return fit();
  }
  const stopping = replying();
  if (go.dataset.does !== (stopping ? "stop" : "send")) {
    go.dataset.does = stopping ? "stop" : "send";
    go.replaceChildren(icon(stopping ? "stop" : "up"));
    go.ariaLabel = stopping ? "Stop" : "Send";
  }
  go.disabled = !stopping && (!canSend() || !say.value.trim());
  say.placeholder = editing ? "Say it differently" : "Message Gemmy";
  if (editing && last()?.mine.id !== editing) editing = ""; // another chat, or it went
  const left = MAX_MESSAGE - say.value.length;
  const words = kern.off ? "Gemmy is off · " + kern.off : !state.online ? "Offline. Gemmy needs a connection." : editing ? "Editing your last message" : left < 200 ? `${left} characters left` : "";
  note.className = "lead" + (kern.off ? " off" : "");
  note.hidden = !words;
  const drop = (): void => {
    editing = "";
    put("");
  };
  if (note.dataset.words !== words) {
    note.dataset.words = words;
    note.replaceChildren(words, ...(editing && !kern.off && state.online ? [button("link", drop, "Cancel")] : []));
  }
  follow();
}

function put(text: string): void {
  say.value = text;
  grow();
  drawComposer();
}

function submit(): void {
  const text = say.value;
  if (!text.trim() || !canSend()) return;
  const again = editing;
  editing = "";
  put("");
  toLatest();
  if (!desk.matches) say.blur(); // the keyboard makes room for the answer
  void (again ? resend(text) : send(text));
}

export function wireComposer(show: () => void): void {
  latest.append(icon("down"));
  latest.onclick = () => toLatest(true);
  // Keep the keyboard, so the button is still under the finger when it lifts.
  for (const b of [go, latest]) b.onpointerdown = (event) => event.preventDefault();
  go.onclick = (event) => {
    if (!replying()) return; // the form sends
    event.preventDefault();
    stop();
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    if (!replying()) submit();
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
  say.onfocus = say.onblur = () => setTimeout(fit, 0);
  window.visualViewport?.addEventListener("resize", fit);
  window.visualViewport?.addEventListener("scroll", fit);
  view.addEventListener("scroll", scrolled, { passive: true });
  // Pulling the chat down puts the keyboard away, as in any messages app.
  view.addEventListener("touchmove", () => document.activeElement === say && say.blur(), { passive: true });
  new ResizeObserver(follow).observe(chatRoot);
  new ResizeObserver(follow).observe(view);

  const fill = (text: string, edit = ""): void => {
    if (state.view !== "kern") show();
    editing = edit;
    put(text);
    if (!text && !desk.matches) return; // a new chat on a phone: show the ideas, not the keyboard
    say.focus();
    say.setSelectionRange(text.length, text.length);
  };
  box.fill = (text) => fill(text);
  box.edit = (msg) => fill(msg.text, msg.id);
}
